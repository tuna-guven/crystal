//! Live mode's runs (`edit` of a Markdown note, steps LE1 to LE7, LR1,
//! LI1, LI2): which bytes of the editor's text are shown, hidden or
//! replaced, and in which style; which elements the cursor reveals; and
//! each line's layout (`layout`: the viewer's indent, list markers, quote
//! bars and heading icons, standing in for the line's leading markup).
//!
//! The text is parsed with pulldown-cmark, as the viewer parses it
//! (`md::events`), keeping each event's source range. Text the
//! parser decodes (entities, escapes) is never used: a run is always a
//! range of the editor's own text, drawn through the editor's own checks,
//! or a fixed string from here.
//!
//! The text is walked once, in order. Between two events lies markup:
//! inside emphasis, strong, strikethrough, a link, an image or a heading
//! it is hidden (`**`, `[`, `](url)`, `## `), anywhere else it is shown
//! as written. A line break is never hidden, so lines stay lines.
//!
//! Blocks look as in the viewer: a task box `[ ]` or `[x]` is dimmed, a
//! rule becomes a gray line, a code block's text is gray. A footnote is
//! its number (`Show::Sup`), an inline one `¹(text)` (MD7). A table's cells
//! are styled; its pipes and `|---|` line are shown as written here (the
//! view boxes a table that is not edited, steps LT1 to LT3).

pub mod layout;

use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, LinkType, Tag, TagEnd};
use zeroize::Zeroizing;

use crate::md::bare::{Bare, links as bare_links};
use crate::md::blocks::blocks;
use crate::md::callout::callout;
use crate::md::comment::hidden;
use crate::md::footnotes::{Inline, Numbers};
use crate::md::highlight::marks;
use crate::md::link::clickable;
use crate::md::notelink::note_link;
use crate::md::props::{Part, link, rows, widest};
use crate::md::render::{CODE, HIGHLIGHT_BG, LINK, QUOTE_BAR, eq_ci, heading_mark};
use crate::md::tex::{Out, pieces};
use crate::md::{Frontmatter, events, frontmatter, heading_text, math_fence};
use crate::notes::Fragment;
use crate::ui::grid::{Mods, Style, display_width};

/// How a run's bytes are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    /// As written, in the run's style.
    Text,
    /// Not at all: zero columns.
    Hidden,
    /// A rule's line in their place, to the row's end as in the viewer
    /// (`glyph::put`); one column when rows are measured, so it never
    /// wraps.
    Rule,
    /// Spaces in their place, this many columns: a property's `: `
    /// drawn as its key's padding (MD4).
    Pad(u16),
    /// A footnote's number in superscript (MD7), as the viewer draws it.
    Sup(u32),
    /// A fixed string: an inline footnote's `(` and `)` (MD7), a TeX
    /// command's symbol (MD20).
    Fixed(&'static str),
}

impl Show {
    /// The columns a rule's line counts, drawn once at its run's start;
    /// `None` for text as written or hidden.
    pub fn columns(self) -> Option<usize> {
        match self {
            Show::Text | Show::Hidden => None,
            Show::Rule => Some(1),
            Show::Pad(columns) => Some(usize::from(columns)),
            Show::Sup(number) => Some(number.max(1).ilog10() as usize + 1),
            Show::Fixed(s) => Some(display_width(s)),
        }
    }
}

/// A range of the text and how it is drawn. Holds offsets, never text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub range: Range<usize>,
    pub show: Show,
    pub style: Style,
}

/// What the markup and text inside an open tag look like.
#[derive(Clone, Copy)]
struct Frame {
    style: Style,
    /// Markup here is hidden.
    hide: bool,
}

/// A task box or a list's number, a property's key, dimmed as in the
/// viewer.
const TASK: Style = Style::PLAIN.mods(Mods::DIM);

/// A note's text as live mode sees it.
pub struct Parsed {
    /// In order, without gaps or overlaps, from 0 to the text's end, each
    /// non-empty and on char boundaries.
    pub runs: Vec<Run>,
    /// Each element the cursor reveals (step LR1), by start: an inline
    /// tag, inline code, a fenced code block, a rule, or a heading's
    /// closing markup, without a final line break. Every byte the runs do
    /// not show as written lies in one, or in a line's leading markup
    /// (the layout's).
    pub elements: Vec<Range<usize>>,
    /// Each line indented as in the viewer (steps LI1, LI2).
    pub layout: layout::Layout,
    /// The links a click follows (step LF3), in order.
    pub links: Vec<Link>,
    /// Code: each code block and inline code span, without a final line
    /// break, in order. Drawn as written, it keeps the code style.
    pub code: Vec<Range<usize>>,
    /// Each fenced code block, from its first line's start (a list
    /// item's `- ` before the fence included), and its fences (without
    /// line breaks): the cursor on the block's lines shows its fences,
    /// its code stays styled.
    pub fenced: Vec<(Range<usize>, Vec<Range<usize>>)>,
}

/// A link a click follows (step LF3). Holds offsets, never text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// The whole link as written.
    pub range: Range<usize>,
    /// Where its target is written: a `[[link]]`'s name and fragment, or
    /// a web address `md::link::clickable` accepts.
    pub target: Range<usize>,
    /// A web link: the terminal's to open (Ctrl+click), never Crystal's.
    pub web: bool,
    /// A Markdown link to a note (LK4): `target` is its path as written,
    /// percent-encoded, which `md::notelink` decodes.
    pub markdown: bool,
    /// A bare `www.` link (MD18): it opens as `https://` and the target.
    pub www: bool,
    /// A footnote's number (MD7): where a click puts the cursor, at its
    /// definition's text or its first reference; `target` is unused.
    pub jump: Option<usize>,
}

/// Where `fragment` starts in `body` (step LF3): the text of the heading
/// with that text, ignoring case as the viewer does (past its `#`s, so it
/// stays styled), or the start of the block with that `^id`.
pub fn fragment_at(body: &str, fragment: &Fragment<'_>) -> Option<usize> {
    match fragment {
        Fragment::Block(id) => blocks(body)
            .into_iter()
            .find(|block| {
                block
                    .id
                    .as_ref()
                    .is_some_and(|r| body.get(r.clone()) == Some(*id))
            })
            .map(|block| block.text.start),
        Fragment::Heading(heading) => {
            // The heading's text as the parser reads it, in zeroizing
            // memory: it is note text.
            // Its first text's start, and its text.
            let mut open: Option<(Option<usize>, Zeroizing<String>)> = None;
            for (event, range) in events(body) {
                match event {
                    Event::Start(Tag::Heading { .. }) => {
                        open = Some((None, Zeroizing::new(String::new())));
                    }
                    Event::End(TagEnd::Heading(_)) => {
                        if let Some((start, text)) = open.take()
                            && eq_ci(&text, heading)
                        {
                            return Some(start.unwrap_or(range.start));
                        }
                    }
                    // The heading's text as the index reads it.
                    _ => {
                        if let (Some((start, text)), Some(t)) = (&mut open, heading_text(&event)) {
                            if !matches!(event, Event::SoftBreak | Event::HardBreak) {
                                start.get_or_insert(range.start);
                            }
                            text.push_str(t);
                        }
                    }
                }
            }
            None
        }
    }
}

/// Parses `text` into its runs and elements; `indent_sections` as in the
/// viewer's `render`. The runs and text offsets never depend on it.
pub fn parse(text: &str, indent_sections: bool) -> Parsed {
    let mut out = Runs {
        text,
        runs: Vec::new(),
        elements: Vec::new(),
        code: Vec::new(),
        pos: 0,
    };
    let top = Frame {
        style: Style::PLAIN,
        hide: false,
    };
    let mut stack = vec![top];
    let mut lines = layout::Builder::new(text, indent_sections);
    let mut links = Vec::new();
    // The fenced code block being read: its start, and its fences so far.
    let mut fence: Option<(usize, Vec<Range<usize>>)> = None;
    let mut fenced = Vec::new();
    // Footnotes (MD7): their numbers; each footnote link's index, number
    // and whether it is a definition's, for its jump; by number, the
    // first reference's start and the definition's text.
    let numbers = Numbers::new(text);
    let mut jumps: Vec<(usize, usize, bool)> = Vec::new();
    let mut places: Vec<(Option<usize>, Option<usize>)> = Vec::new();
    // The styles inline footnotes dimmed, to restore at their `]`.
    let mut dimmed: Vec<Style> = Vec::new();
    // Highlights (MD14): their marks, and the styles to restore at each
    // closing one.
    let marks = marks(text);
    let mut highlit: Vec<Style> = Vec::new();
    // Bare links (MD18).
    let bare = bare_links(text);
    // Where a `$$` alone on its line is (MD19): its line has no row.
    let mut math_fences: Vec<usize> = Vec::new();
    // A callout's title (MD10): its style, for the paragraph about to
    // start; then where its line ends and the paragraph's own style.
    let mut title_next: Option<(usize, Style)> = None;
    let mut title: Option<(usize, Style)> = None;
    // Inside the frontmatter, read whole at its start.
    let mut front = false;
    for (event, range) in events(text) {
        if front {
            front = !matches!(event, Event::End(TagEnd::MetadataBlock(_)));
            continue;
        }
        // Read only at its event: `frontmatter` reads the first line,
        // which may be the whole note (MD22: once, not once per event).
        if let Event::Start(Tag::MetadataBlock(_)) = &event
            && let Some(f) = frontmatter(text)
        {
            properties(text, &f, &mut out, &mut lines, &mut links);
            fenced.push(out.fences(&f));
            front = true;
            continue;
        }
        lines.event(&event, &range);
        // A callout's title ends with its line.
        if let Some((end, own)) = title {
            let line_ends = match &event {
                Event::SoftBreak | Event::HardBreak => range.start >= end,
                Event::End(TagEnd::Paragraph | TagEnd::BlockQuote(_)) => true,
                _ => false,
            };
            if line_ends {
                if let Some(frame) = stack.last_mut() {
                    frame.style = own;
                }
                title = None;
            }
        }
        let paragraph = matches!(event, Event::Start(Tag::Paragraph));
        let frame = stack.last().copied().unwrap_or(top);
        // An inline footnote, as the viewer draws it (MD7): its `^` the
        // number, its `[` and `]` a dimmed `(` and `)`, its text dimmed.
        // Highlight marks (MD14) in written text hidden, each pair an
        // element, the text between on the viewer's background.
        if let Event::Text(t) = &event {
            let list = numbers.inline();
            let find = |at: usize, of: fn(&Inline) -> usize| {
                let i = list.partition_point(|f| of(f) < at);
                list.get(i).filter(|f| of(f) == at).copied()
            };
            let caret = range
                .end
                .checked_sub(1)
                .and_then(|at| find(at, |f| f.caret));
            let first = marks.partition_point(|m| m.at < range.start);
            let written = text.get(range.clone()) == Some(&**t);
            let marked = written && marks.get(first).is_some_and(|m| m.at < range.end);
            let i = bare.partition_point(|b| b.range.end <= range.start);
            let linked = written && bare.get(i).is_some_and(|b| b.range.start < range.end);
            if marked || linked || caret.is_some() {
                out.gap(range.start, frame);
                let end = caret.map_or(range.end, |f| f.caret);
                let mut at = range.start;
                for m in marks[first..].iter().take_while(|m| m.at < end) {
                    let style = stack.last().map_or(top.style, |f| f.style);
                    linked_text(&mut out, at..m.at, style, &bare, &mut links);
                    if let Some(frame) = stack.last_mut() {
                        if m.open {
                            out.element(m.at..m.end);
                            highlit.push(style);
                            frame.style = style.bg(HIGHLIGHT_BG);
                        } else if let Some(style) = highlit.pop() {
                            frame.style = style;
                        }
                    }
                    out.hide(m.at..m.at + 2);
                    at = m.at + 2;
                }
                let style = stack.last().map_or(top.style, |f| f.style);
                linked_text(&mut out, at..end, style, &bare, &mut links);
                if let Some(f) = caret {
                    out.element(f.caret..f.close + 1);
                    let number = u32::try_from(f.number).unwrap_or(u32::MAX);
                    out.push(f.caret..range.end, Show::Sup(number), style);
                }
                continue;
            }
            if find(range.start, |f| f.open).is_some() {
                out.gap(range.start, frame);
                out.push(range, Show::Fixed("("), TASK);
                if let Some(frame) = stack.last_mut() {
                    dimmed.push(frame.style);
                    frame.style = add(frame.style, Mods::DIM);
                }
                continue;
            }
            if find(range.start, |f| f.close).is_some() {
                out.gap(range.start, frame);
                out.push(range, Show::Fixed(")"), TASK);
                if let (Some(frame), Some(style)) = (stack.last_mut(), dimmed.pop()) {
                    frame.style = style;
                }
                continue;
            }
        }
        match event {
            Event::Start(tag) => {
                out.gap(range.start, frame);
                let mut inner = frame;
                // A link a click follows: a `[[link]]`, or a web address
                // the viewer would make clickable; its target where it is
                // written (one decoded from escapes is not followed). An
                // embed, `![[name]]`, is a link to its note (0080).
                let link = match &tag {
                    Tag::Link {
                        link_type,
                        dest_url,
                        ..
                    }
                    | Tag::Image {
                        link_type: link_type @ LinkType::WikiLink { .. },
                        dest_url,
                        ..
                    } => Some((link_type, dest_url)),
                    // `![text](note.md)`, as the viewer draws it (LK4).
                    Tag::Image {
                        link_type,
                        dest_url,
                        ..
                    } if note_link(dest_url).is_some_and(|l| !l.file) => {
                        Some((link_type, dest_url))
                    }
                    _ => None,
                };
                if let Some((link_type, dest_url)) = link {
                    let wiki = matches!(link_type, LinkType::WikiLink { .. });
                    let web = !wiki && clickable(dest_url);
                    // A Markdown link naming a note, as the viewer reads it
                    // (LK4); never one to another file type.
                    let address = !matches!(link_type, LinkType::Autolink | LinkType::Email);
                    let markdown =
                        !wiki && !web && address && note_link(dest_url).is_some_and(|l| !l.file);
                    let found = text[range.clone()].find(&**dest_url);
                    if let Some(i) = found.filter(|_| !dest_url.is_empty())
                        && (wiki || web || markdown)
                    {
                        let start = range.start + i;
                        links.push(Link {
                            range: range.clone(),
                            target: start..start + dest_url.len(),
                            web,
                            markdown,
                            www: false,
                            jump: None,
                        });
                    }
                }
                if matches!(
                    tag,
                    Tag::Emphasis
                        | Tag::Strong
                        | Tag::Strikethrough
                        | Tag::Link { .. }
                        | Tag::Image { .. }
                ) {
                    out.element(range.clone());
                }
                // A code block: its fences are elements of their own, so
                // the cursor in its code leaves it styled.
                if let Tag::CodeBlock(kind) = &tag {
                    out.code(range.clone());
                    if matches!(kind, CodeBlockKind::Fenced(_)) {
                        fence = Some((range.start, Vec::new()));
                    }
                }
                match tag {
                    Tag::Emphasis => inner.style = add(frame.style, Mods::ITALIC),
                    Tag::Strong => inner.style = add(frame.style, Mods::BOLD),
                    Tag::Strikethrough => inner.style = add(frame.style, Mods::CROSSED_OUT),
                    Tag::Link { .. }
                    | Tag::Image {
                        link_type: LinkType::WikiLink { .. },
                        ..
                    } => inner.style = LINK,
                    Tag::Image { ref dest_url, .. }
                        if note_link(dest_url).is_some_and(|l| !l.file) =>
                    {
                        inner.style = LINK
                    }
                    Tag::Image { .. } => inner.style = add(frame.style, Mods::DIM),
                    Tag::Heading { level, .. } => inner.style = heading_mark(level).1,
                    // A footnote's definition: its `[^1]:` its number, a
                    // link back to its first reference, the blanks after
                    // it one column, as the viewer's hanging marker
                    // (MD7).
                    Tag::FootnoteDefinition(ref label) => {
                        let n = numbers.number(label).unwrap_or(0);
                        let written = &text[range.clone()];
                        let marker = range.start + written.find("]:").map_or(0, |i| i + 2);
                        let after = &text[marker..range.end];
                        let content =
                            marker + after.len() - after.trim_start_matches([' ', '\t']).len();
                        let referenced = numbers.referenced(n);
                        out.element(range.start..marker);
                        let number = u32::try_from(n).unwrap_or(u32::MAX);
                        let style = if referenced { LINK } else { TASK };
                        out.push(range.start..marker, Show::Sup(number), style);
                        if content > marker {
                            out.push(marker..content, Show::Pad(1), Style::PLAIN);
                        }
                        let width = Show::Sup(number).columns().unwrap_or(1) + 1;
                        lines.footnote_width(u16::try_from(width).unwrap_or(2));
                        if referenced {
                            jumps.push((links.len(), n, true));
                            links.push(Link {
                                range: range.start..marker,
                                target: range.start..marker,
                                web: false,
                                markdown: false,
                                www: false,
                                jump: None,
                            });
                            place(&mut places, n).1.get_or_insert(content);
                        }
                    }
                    // A callout (MD10): its `[!type]` and the blanks after
                    // it an element, drawn as the viewer draws it: its
                    // `[` the type's icon and its `!` a blank (CB5), then
                    // its title bold in its color, or its type's label;
                    // the rest hidden.
                    Tag::BlockQuote(_) => {
                        if let Some(c) = callout(text, range.start) {
                            let style = c.look.title();
                            let (bang, after) = (c.marker.start + 1, c.marker.start + 2);
                            out.push(out.pos..c.marker.start, Show::Text, Style::PLAIN);
                            out.element(c.marker.start..c.title.start.max(c.marker.end));
                            out.push(c.marker.start..bang, Show::Fixed(c.look.icon), style);
                            out.push(bang..after, Show::Pad(1), Style::PLAIN);
                            match c.look.label.filter(|_| c.title.is_empty()) {
                                Some(label) => {
                                    out.push(after..c.marker.end, Show::Fixed(label), style)
                                }
                                None if c.title.is_empty() => {
                                    out.push(c.kind.clone(), Show::Text, style);
                                    out.hide(c.kind.end..c.marker.end);
                                }
                                None => out.hide(after..c.marker.end),
                            }
                            out.hide(out.pos..c.title.start);
                            title_next = Some((line_end(text, c.marker.start), style));
                        }
                    }
                    // A table's header, bold as in the viewer.
                    Tag::TableHead => inner.style = add(frame.style, Mods::BOLD),
                    Tag::CodeBlock(_) => inner.style = CODE,
                    // A numbered item's number, dimmed as in the viewer.
                    Tag::Item => {
                        let digits = text[range.start..]
                            .bytes()
                            .take_while(u8::is_ascii_digit)
                            .count();
                        let mark = text.as_bytes().get(range.start + digits);
                        if digits > 0 && matches!(mark, Some(b'.' | b')')) {
                            out.push(range.start..range.start + digits + 1, Show::Text, TASK);
                        }
                    }
                    _ => {}
                }
                inner.hide |= matches!(
                    tag,
                    Tag::Emphasis
                        | Tag::Strong
                        | Tag::Strikethrough
                        | Tag::Link { .. }
                        | Tag::Image { .. }
                        | Tag::CodeBlock(CodeBlockKind::Fenced(_))
                );
                stack.push(inner);
            }
            Event::End(tag) => {
                // The closing markup belongs to the tag. A heading is no
                // element: it stays styled while the cursor is in its
                // text, and its leading `#`s are the line's markup (the
                // layout's); only closing `#`s or a Setext underline are
                // hidden here, as an element of their own.
                let start = out.pos;
                if matches!(tag, TagEnd::Heading(_)) {
                    out.hide(start..range.end);
                    out.element(start..range.end);
                } else {
                    out.gap(range.end, frame);
                }
                // A fenced block's closing fence (or both, if it has no
                // code): from its code's end to its own.
                if let (TagEnd::CodeBlock, Some((block, mut fences))) = (tag, fence.take()) {
                    let first = if fences.is_empty() { block } else { start };
                    fences.extend(out.element(first..range.end));
                    // From the line's start: a cursor on an item's `- `
                    // is on the fence's line, hidden with it otherwise.
                    let line = text[..block].rfind('\n').map_or(0, |i| i + 1);
                    fenced.push((line..range.end, fences));
                }
                stack.pop();
            }
            Event::Code(_) => {
                out.gap(range.start, frame);
                out.element(range.clone());
                out.code(range.clone());
                // The backticks around inline code are hidden.
                let inner = text[range.clone()].trim_matches('`');
                let start = range.start + (text[range.clone()].len() - inner.len()) / 2;
                let ticks = start - range.start;
                let end = range.end - ticks;
                out.hide(range.start..start);
                if start < end {
                    out.push(start..end, Show::Text, code(frame.style));
                }
                out.hide(end..range.end);
            }
            // Math (MD19): its `$` or `$$` hidden as inline code's
            // backticks, its TeX in the code style; a `$$` alone on its
            // line is a fence, a line with no row until the cursor is in
            // the math, as the viewer gives it none.
            Event::InlineMath(_) | Event::DisplayMath(_) => {
                out.gap(range.start, frame);
                out.element(range.clone());
                out.code(range.clone());
                let marks = if matches!(event, Event::DisplayMath(_)) {
                    2
                } else {
                    1
                };
                // Delimited by its `$`s as written, as the parser gives it;
                // else drawn as written (MD22: never a mark hidden that is
                // not one).
                let delimited = text.get(range.clone()).is_some_and(|w| {
                    w.len() >= 2 * marks
                        && w.as_bytes()[..marks].iter().all(|&b| b == b'$')
                        && w.as_bytes()[w.len() - marks..].iter().all(|&b| b == b'$')
                });
                if !delimited {
                    out.push(range, Show::Text, code(frame.style));
                    continue;
                }
                let (open, close) = (range.start + marks, range.end - marks);
                out.hide(range.start..open);
                // Common TeX as Unicode (MD20), as the viewer draws it.
                for piece in pieces(text, open..close.max(open)) {
                    match piece.out {
                        Out::Text => out.push(piece.range, Show::Text, code(frame.style)),
                        Out::Hidden => out.hide(piece.range),
                        Out::Symbol(s) => out.push(piece.range, Show::Fixed(s), code(frame.style)),
                    }
                }
                out.hide(close..range.end);
                if marks == 2 {
                    let fences: Vec<Range<usize>> = [range.start..open, close..range.end]
                        .into_iter()
                        .filter(|f| math_fence(text, f.start))
                        .collect();
                    if !fences.is_empty() {
                        let line = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
                        math_fences.extend(fences.iter().map(|f| f.start));
                        fenced.push((line..range.end, fences));
                    }
                }
            }
            Event::Rule => {
                out.gap(range.start, frame);
                // The line break after it stays shown.
                let end = range.start + text[range].trim_end_matches(['\n', '\r']).len();
                out.element(out.pos..end);
                out.push(out.pos..end, Show::Rule, QUOTE_BAR);
            }
            Event::TaskListMarker(_) => {
                out.gap(range.start, frame);
                out.push(range, Show::Text, TASK);
            }
            // A footnote reference: its number, a link to its definition
            // (MD7).
            Event::FootnoteReference(label) => {
                out.gap(range.start, frame);
                match numbers.number(&label) {
                    Some(n) => {
                        out.element(range.clone());
                        let number = u32::try_from(n).unwrap_or(u32::MAX);
                        out.push(range.clone(), Show::Sup(number), LINK);
                        jumps.push((links.len(), n, false));
                        links.push(Link {
                            range: range.clone(),
                            target: range.clone(),
                            web: false,
                            markdown: false,
                            www: false,
                            jump: None,
                        });
                        place(&mut places, n).0.get_or_insert(range.start);
                    }
                    None => out.push(range, Show::Text, frame.style),
                }
            }
            _ => {
                // A fenced block's first code: its opening fence ends here.
                if let Some((block, fences)) = &mut fence
                    && fences.is_empty()
                {
                    fences.extend(out.element(*block..range.start));
                    // Marked, even when the fence made no element.
                    if fences.is_empty() {
                        fences.push(*block..*block);
                    }
                }
                out.gap(range.start, frame);
                out.push(range, Show::Text, frame.style);
            }
        }
        // The callout's first paragraph: its title's line in the title's
        // style.
        if paragraph
            && let Some((end, style)) = title_next.take()
            && let Some(frame) = stack.last_mut()
        {
            title = Some((end, frame.style));
            frame.style = style;
        }
    }
    out.push(out.pos..text.len(), Show::Text, Style::PLAIN);
    out.elements.sort_by_key(|range| range.start);
    // A reference leads to its definition's text, a definition back to
    // the first reference.
    for (i, n, definition) in jumps {
        let (first, text) = places.get(n).copied().unwrap_or_default();
        links[i].jump = if definition { first } else { text };
    }
    // Comments (MD16), as Obsidian's live preview draws them: as written
    // and dimmed, nothing in them styled, followed or boxed.
    let comments = lines.comments().to_vec();
    let inside = |r: &Range<usize>| hidden(&comments, text, r);
    if !comments.is_empty() {
        out.runs = as_written(out.runs, &comments);
        out.elements.retain(|e| !inside(e));
        out.code.retain(|c| !inside(c));
        links.retain(|l| !inside(&l.range));
        fenced.retain(|(block, _)| !inside(block));
    }
    let mut layout = lines.finish();
    for at in math_fences {
        let i = layout.lines.partition_point(|l| l.markup.start <= at);
        if let Some(line) = i.checked_sub(1).and_then(|i| layout.lines.get_mut(i)) {
            line.skip = true;
        }
    }
    if !comments.is_empty() {
        commented(&mut layout, text, &inside);
    }
    // Each table column's widest cell as drawn (step LT1).
    for table in &mut layout.tables {
        table.widths = vec![0; table.aligns.len()];
        for (_, cells) in &table.rows {
            for (width, cell) in table.widths.iter_mut().zip(cells) {
                let drawn = u16::try_from(drawn_width(text, &out.runs, cell));
                *width = (*width).max(drawn.unwrap_or(u16::MAX));
            }
        }
    }
    Parsed {
        runs: out.runs,
        elements: out.elements,
        layout,
        links,
        code: out.code,
        fenced,
    }
}

/// `range`, written text in `style`, its bare links (MD18) drawn as the
/// viewer draws them, each an element and a link a click follows.
fn linked_text(
    out: &mut Runs<'_>,
    range: Range<usize>,
    style: Style,
    bare: &[Bare],
    links: &mut Vec<Link>,
) {
    let mut at = range.start;
    let i = bare.partition_point(|b| b.range.end <= at);
    for b in bare[i..].iter().take_while(|b| b.range.end <= range.end) {
        if b.range.start < at {
            continue;
        }
        out.push(at..b.range.start, Show::Text, style);
        out.element(b.range.clone());
        let link = LINK.mods(style.mods | Mods::UNDERLINED);
        out.push(b.range.clone(), Show::Text, link);
        links.push(Link {
            range: b.range.clone(),
            target: b.range.clone(),
            web: true,
            markdown: false,
            www: b.www,
            jump: None,
        });
        at = b.range.end;
    }
    out.push(at..range.end, Show::Text, style);
}

/// `runs` with every byte in one of `comments` shown as written, dimmed.
fn as_written(runs: Vec<Run>, comments: &[Range<usize>]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::with_capacity(runs.len());
    let mut push = |range: Range<usize>, show: Show, style: Style| {
        if let Some(last) = out.last_mut()
            && last.range.end == range.start
            && (last.show, last.style) == (show, style)
            && show == Show::Text
        {
            last.range.end = range.end;
        } else {
            out.push(Run { range, show, style });
        }
    };
    let mut i = 0;
    for run in runs {
        let mut at = run.range.start;
        while at < run.range.end {
            while comments.get(i).is_some_and(|c| c.end <= at) {
                i += 1;
            }
            match comments.get(i) {
                Some(c) if c.start <= at => {
                    let end = c.end.min(run.range.end);
                    push(at..end, Show::Text, TASK);
                    at = end;
                }
                c => {
                    let end = c.map_or(run.range.end, |c| c.start.min(run.range.end));
                    // Outside, a run keeps its look: a comment starts and
                    // ends in text, so only text runs are cut.
                    push(at..end, run.show, run.style);
                    at = end;
                }
            }
        }
    }
    out
}

/// The lines wholly in a comment drawn as written: no prefix for their
/// markup, no fence skipped, no gap, no code box; no fold or table
/// starts there (nor a section: `layout::Builder`). A `[!secret]` stays
/// covered.
fn commented(layout: &mut layout::Layout, text: &str, inside: &dyn Fn(&Range<usize>) -> bool) {
    let starts: Vec<usize> = layout.lines.iter().map(|l| l.markup.start).collect();
    let mut whole = vec![false; starts.len()];
    for (i, line) in layout.lines.iter_mut().enumerate() {
        let start = starts[i];
        let end = starts.get(i + 1).copied().unwrap_or(text.len());
        if inside(&(start..end)) {
            whole[i] = true;
            line.markup = start..start;
            line.first = 0..0;
            line.rest = 0..0;
            line.skip = false;
            line.gap = false;
            line.code = None;
        }
    }
    let line_of = |at: usize| starts.partition_point(|&s| s <= at).saturating_sub(1);
    layout.callouts.retain(|&(at, _, _)| !whole[line_of(at)]);
    layout.tables.retain(|t| {
        !t.lines
            .clone()
            .any(|i| whole.get(i).copied().unwrap_or(false))
    });
}

/// The places of footnote `n`, by number, made room for.
fn place(
    places: &mut Vec<(Option<usize>, Option<usize>)>,
    n: usize,
) -> &mut (Option<usize>, Option<usize>) {
    if places.len() <= n {
        places.resize(n + 1, (None, None));
    }
    &mut places[n]
}

/// The frontmatter's lines drawn as the viewer's properties (MD4), as
/// `props::rows` says: keys dimmed, `: ` as the padding to the values'
/// column (`Show::Pad`), a `[[link]]` value as a link, quotes, brackets
/// and an item's `- ` hidden, a line Crystal does not read dimmed as
/// written. Each line is an element: the cursor on it shows it as
/// written.
fn properties(
    text: &str,
    f: &Frontmatter,
    out: &mut Runs<'_>,
    lines: &mut layout::Builder<'_>,
    links: &mut Vec<Link>,
) {
    let inner = &text[f.inner.clone()];
    let rows = rows(inner);
    let widest = widest(inner, &rows);
    let at = |r: &Range<usize>| f.inner.start + r.start..f.inner.start + r.end;
    let mut items = Vec::new();
    for row in &rows {
        if row.item {
            let markup_end = row.parts.first().map_or(row.line.end, |(_, r)| r.start);
            items.push((f.inner.start + row.line.start, f.inner.start + markup_end));
        }
        // After a key: its width, for the padding before its values.
        let mut key = None;
        for (part, range) in &row.parts {
            let written = at(range);
            if let Some(width) = key.take()
                && out.pos < written.start
            {
                let pad = u16::try_from(widest.saturating_sub(width) + 2).unwrap_or(u16::MAX);
                out.push(out.pos..written.start, Show::Pad(pad), Style::PLAIN);
            }
            out.hide(out.pos..written.start);
            match part {
                Part::Key => {
                    key = Some(display_width(&text[written.clone()]));
                    out.push(written, Show::Text, TASK);
                }
                Part::Sep | Part::Raw => out.push(written, Show::Text, TASK),
                Part::Value => match link(inner, range.clone()) {
                    Some(l) => {
                        let shown = at(&l.shown);
                        links.push(Link {
                            range: written.clone(),
                            target: at(&l.target),
                            web: false,
                            markdown: false,
                            www: false,
                            jump: None,
                        });
                        out.hide(written.start..shown.start);
                        out.push(shown.clone(), Show::Text, LINK);
                        out.hide(shown.end..written.end);
                    }
                    None => out.push(written, Show::Text, Style::PLAIN),
                },
            }
        }
        out.element(at(&row.line));
    }
    out.hide(out.pos..f.all.end);
    lines.frontmatter(f, &items, u16::try_from(widest + 2).unwrap_or(u16::MAX));
}

/// Where the line starting at `start` ends: its line break (`\r\n`'s
/// `\r`) or the text's end.
pub fn line_end(text: &str, start: usize) -> usize {
    let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
    if text[..end].ends_with('\r') {
        end - 1
    } else {
        end
    }
}

/// How far the cursor still counts as in a table cell whose text (without
/// the spaces around it) is `cell` (steps TB1 to TB6): up to the spaces
/// after the text, so a space typed at a cell's end leaves the cursor in
/// the cell, drawn right after its text, and the table boxed.
pub fn cell_reach(text: &str, cell: &Range<usize>) -> usize {
    let after = text.get(cell.end..).unwrap_or("");
    cell.end + after.bytes().take_while(|&b| b == b' ').count()
}

/// The columns `range` takes as `runs` draw it on one line: hidden bytes
/// none, a fixed string its own width.
pub fn drawn_width(text: &str, runs: &[Run], range: &Range<usize>) -> usize {
    let first = runs.partition_point(|run| run.range.end <= range.start);
    runs[first..]
        .iter()
        .take_while(|run| run.range.start < range.end)
        .map(|run| match run.show {
            Show::Text => {
                let part = run.range.start.max(range.start)..run.range.end.min(range.end);
                display_width(&text[part])
            }
            Show::Hidden => 0,
            show if run.range.start >= range.start => show.columns().unwrap_or(0),
            _ => 0,
        })
        .sum()
}

fn add(style: Style, mods: Mods) -> Style {
    style.mods(style.mods.union(mods))
}

/// Inline code: the viewer's code style, kept bold or crossed out by an
/// outer tag.
fn code(outer: Style) -> Style {
    CODE.mods(outer.mods)
}

/// The runs built so far, up to `pos`, and the elements found.
struct Runs<'a> {
    text: &'a str,
    runs: Vec<Run>,
    elements: Vec<Range<usize>>,
    code: Vec<Range<usize>>,
    pos: usize,
}

impl Runs<'_> {
    /// Records an element, without its final line break.
    fn element(&mut self, range: Range<usize>) -> Option<Range<usize>> {
        let range = self.trimmed(range)?;
        self.elements.push(range.clone());
        Some(range)
    }

    /// The frontmatter `f`'s fences, as elements (no line break), and the
    /// range they are shown in, as a fenced code block's (`fenced`).
    fn fences(&mut self, f: &Frontmatter) -> (Range<usize>, Vec<Range<usize>>) {
        let close = f.inner.end..f.all.end;
        let fences: Vec<Range<usize>> = [0..f.inner.start, close]
            .into_iter()
            .filter_map(|r| self.element(r))
            .collect();
        let end = fences.last().map_or(f.all.end, |r| r.end);
        (f.all.start..end, fences)
    }

    /// Records code (a block or an inline span), without its line break.
    fn code(&mut self, range: Range<usize>) {
        if let Some(range) = self.trimmed(range) {
            self.code.push(range);
        }
    }

    /// `range` without a final line break; `None` if nothing is left.
    fn trimmed(&self, range: Range<usize>) -> Option<Range<usize>> {
        let end = range.start
            + self.text[range.clone()]
                .trim_end_matches(['\n', '\r'])
                .len();
        (range.start < end).then_some(range.start..end)
    }

    /// Adds `range` (its part past `pos`), joined to the last run when
    /// drawn alike.
    fn push(&mut self, range: Range<usize>, show: Show, style: Style) {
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
    fn hide(&mut self, range: Range<usize>) {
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
    fn gap(&mut self, end: usize, frame: Frame) {
        if frame.hide {
            self.hide(self.pos..end);
        } else {
            self.push(self.pos..end, Show::Text, Style::PLAIN);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::md::render::DASHES;
    use crate::ui::grid::Color;
    use proptest::prelude::*;

    fn runs(text: &str) -> Vec<Run> {
        parse(text, true).runs
    }

    /// The text as live mode shows it: hidden bytes left out, fixed
    /// strings in place.
    fn shown(text: &str) -> String {
        runs(text)
            .iter()
            .map(|run| match run.show {
                Show::Text => text[run.range.clone()].to_owned(),
                Show::Hidden => String::new(),
                Show::Rule => DASHES.to_owned(),
                Show::Pad(n) => " ".repeat(usize::from(n)),
                Show::Sup(n) => crate::md::footnotes::superscript(n as usize),
                Show::Fixed(s) => s.to_owned(),
            })
            .collect()
    }

    /// Highlights (MD14): the marks hidden, the pair an element, the
    /// text between on the viewer's background; as written in code.
    #[test]
    fn highlights_hide_their_marks() {
        let text = "a ==b *c*== d `==e==` ==f ==g==^[n]";
        assert_eq!(shown(text), "a b c d ==e== ==f g¹(n)");
        assert_eq!(style_of(text, "b").bg, HIGHLIGHT_BG);
        let c = style_of(text, "c");
        assert!(c.bg == HIGHLIGHT_BG && c.mods.contains(Mods::ITALIC));
        assert_eq!(style_of(text, " d").bg, crate::ui::grid::Color::Default);
        let parsed = parse(text, true);
        assert!(parsed.elements.contains(&(2..11)));
        assert!(parsed.elements.contains(&(26..31)));
    }

    /// Math (MD19): its `$` and `$$` hidden, its TeX code, each an
    /// element; a `$$` alone on its line a fence.
    #[test]
    fn math_hides_its_marks() {
        let text = "a $x_1$ $$y$$\n\n$$\nz\n$$";
        assert_eq!(shown(text), "a x₁ y\n\n\nz\n");
        assert_eq!(style_of(text, "x"), CODE);
        let parsed = parse(text, true);
        assert!(parsed.elements.contains(&(2..7)) && parsed.code.contains(&(15..22)));
        assert_eq!(parsed.fenced, [(15..22, vec![15..17, 20..22])]);
        assert!(parsed.layout.lines[2].skip && !parsed.layout.lines[3].skip);
    }

    /// The style of the first shown run holding `part`.
    fn style_of(text: &str, part: &str) -> Style {
        let at = text.find(part).unwrap();
        runs(text)
            .into_iter()
            .find(|run| run.show == Show::Text && run.range.contains(&at))
            .unwrap()
            .style
    }

    #[test]
    fn inline_markup_is_hidden_and_styled() {
        let text = "a **bold** *it* ~~gone~~ `code` b";
        assert_eq!(shown(text), "a bold it gone code b");
        assert!(style_of(text, "bold").mods.contains(Mods::BOLD));
        assert!(style_of(text, "it").mods.contains(Mods::ITALIC));
        assert!(style_of(text, "gone").mods.contains(Mods::CROSSED_OUT));
        assert_eq!(style_of(text, "code"), CODE);
        assert_eq!(style_of(text, "a "), Style::PLAIN);
        // Nested: bold and italic both.
        let text = "***both***";
        assert_eq!(shown(text), "both");
        let mods = style_of(text, "both").mods;
        assert!(mods.contains(Mods::BOLD) && mods.contains(Mods::ITALIC));
        // Double backticks, and a backtick inside.
        assert_eq!(shown("``a`b``"), "a`b");
    }

    #[test]
    fn links_show_their_words() {
        let text = "see [the site](https://example.org) and [[Note|alias]] or [[Plain]]";
        assert_eq!(shown(text), "see the site and alias or Plain");
        assert_eq!(style_of(text, "the site"), LINK);
        assert_eq!(style_of(text, "alias"), LINK);
        assert_eq!(style_of(text, "Plain"), LINK);
        assert_eq!(shown("![alt](x.png)"), "alt");
    }

    #[test]
    fn headings_get_the_viewers_style() {
        // The leading `#`s are the line's markup, the icon the layout's
        // (step LI2): the runs show them.
        let text = "## Title\nbody";
        let style = heading_mark(pulldown_cmark::HeadingLevel::H2).1;
        assert_eq!(shown(text), "## Title\nbody");
        assert_eq!(style_of(text, "Title"), style);
        assert_eq!(style.fg, Color::Green);
        assert_eq!(style_of(text, "body"), Style::PLAIN);
        // Closing `#`s hidden; a Setext heading keeps its line break and
        // hides its underline.
        assert_eq!(shown("# A ##"), "# A");
        assert_eq!(shown("Title\n==="), "Title\n");
    }

    #[test]
    fn line_breaks_and_other_markup_stay() {
        // A strong span over two lines keeps its line break.
        assert_eq!(shown("**a\nb**"), "a\nb");
        assert_eq!(shown("**a\r\nb**"), "a\r\nb");
        // Numbers and blank lines are shown as written; a table's pipes
        // too, its cells styled (step LT1).
        let table = "| a | **b** |\n|---|---|\n| 1 | 2 |";
        assert_eq!(shown(table), "| a | b |\n|---|---|\n| 1 | 2 |");
        assert!(style_of(table, "b").mods.contains(Mods::BOLD));
        assert!(style_of(table, "a").mods.contains(Mods::BOLD));
        assert_eq!(style_of(table, "1"), Style::PLAIN);
        for text in ["1. one\n2. two", "plain\n\n\nblank lines"] {
            assert_eq!(shown(text), text);
        }
    }

    /// Blocks look as in the viewer (step LE4).
    #[test]
    fn blocks_look_as_in_the_viewer() {
        // A task box dimmed. List markers and quotes' `>`s are leading
        // markup: the layout's (steps LI1, LI2).
        let text = "- item\n+ [ ] task";
        assert_eq!(style_of(text, "[ ]"), TASK);
        // A list's number, dimmed as in the viewer.
        assert_eq!(style_of("12) twelve", "12)"), TASK);
        assert_eq!(style_of("12) twelve", "twelve"), Style::PLAIN);
        assert_eq!(style_of(text, "item"), Style::PLAIN);
        assert_eq!(shown("> a > b"), "> a > b");
        // A fenced code block: fences hidden, rows kept, text gray.
        let text = "```rust\nlet x;\n```\nafter";
        assert_eq!(shown(text), "\nlet x;\n\nafter");
        assert_eq!(style_of(text, "let x;"), CODE);
        assert_eq!(style_of(text, "after"), Style::PLAIN);
        // An indented one stays, gray.
        let text = "    code\n";
        assert_eq!(shown(text), text);
        assert_eq!(style_of(text, "code"), CODE);
        // Rules, after a blank line (else `---` makes a heading).
        assert_eq!(shown("a\n\n---\nb"), format!("a\n\n{DASHES}\nb"));
        assert_eq!(shown("***"), DASHES);
        let rule = runs("***").into_iter().next().unwrap();
        assert_eq!(rule.style, QUOTE_BAR);
    }

    /// Links a click follows (step LF3): a `[[link]]` and a web address
    /// the viewer makes clickable, their targets where written; another
    /// address is not one.
    #[test]
    fn links_record_their_targets() {
        let text = "see [[Note#Head|alias]], [site](https://example.org) and [rel](notes.md)";
        let links = parse(text, true).links;
        let targets: Vec<(&str, bool, bool)> = links
            .iter()
            .map(|link| (&text[link.target.clone()], link.web, link.markdown))
            .collect();
        // A Markdown link to a note is one too (LK4).
        assert_eq!(
            targets,
            [
                ("Note#Head", false, false),
                ("https://example.org", true, false),
                ("notes.md", false, true)
            ]
        );
        assert_eq!(&text[links[0].range.clone()], "[[Note#Head|alias]]");
        // An embed is a note link too (decision 0080); an image is none.
        let text = "![[Note]] ![x](y.png)";
        let links = parse(text, true).links;
        assert_eq!(links.len(), 1);
        assert_eq!(&text[links[0].target.clone()], "Note");
    }

    /// Where a link's fragment leads (step LF3): a heading's text, matched
    /// ignoring case; a block's start; nothing for a missing one.
    /// Frontmatter as the viewer's properties (MD4): keys dimmed and
    /// padded, `: `, quotes and brackets hidden, a `[[link]]` value a link
    /// to follow; its fences skipped, shown with the cursor in it, each
    /// line an element.
    #[test]
    fn frontmatter_is_drawn_as_properties() {
        let text =
            "---\ntitle: \"A\"\ntags: [x, 'y']\nup: \"[[plan#G|P]]\"\nal:\n  - one\n# c\n---\nbody";
        assert_eq!(
            shown(text),
            "\ntitle  A\ntags   x, y\nup     P\nal\none\n# c\n\nbody"
        );
        assert_eq!(style_of(text, "title"), TASK);
        assert_eq!(style_of(text, "# c"), TASK);
        assert_eq!(style_of(text, "P]"), LINK);
        let parsed = parse(text, true);
        let targets: Vec<&str> = parsed
            .links
            .iter()
            .map(|l| &text[l.target.clone()])
            .collect();
        assert_eq!(targets, ["plan#G"]);
        // The fences and the item's `  - ` have no row or are the
        // layout's; every line is an element.
        let lines = &parsed.layout.lines;
        let skipped: Vec<bool> = lines.iter().map(|l| l.skip).collect();
        assert_eq!(
            skipped,
            [true, false, false, false, false, false, false, true, false]
        );
        assert_eq!(&text[lines[5].markup.clone()], "  - ");
        assert_eq!(
            parsed.layout.prefix(&lines[5].first),
            [("       ", Style::PLAIN)]
        );
        let at = |line: &str| text.find(line).map(|i| i..i + line.len());
        for line in ["---", "title: \"A\"", "  - one", "# c"] {
            assert!(parsed.elements.contains(&at(line).unwrap()), "{line}");
        }
        assert_eq!(
            parsed.fenced,
            [(
                0..text.len() - 5,
                vec![0..3, text.len() - 8..text.len() - 5]
            )]
        );
    }

    /// Footnotes as the viewer draws them (MD7): a reference and a
    /// definition's `[^1]:` its number, a link with a jump to the other;
    /// an inline footnote `¹(text)`, its text dimmed; an unused
    /// definition's number dimmed, no link. Each is an element.
    #[test]
    fn footnotes_are_drawn_as_numbers() {
        let text = "a[^n] b^[c *d*] e[^x]\n\n[^n]:  N\n[^z]: Z";
        assert_eq!(shown(text), "a¹ b²(c d) e[^x]\n\n¹ N\n³ Z");
        let reference = runs(text).into_iter().find(|r| r.range == (1..5)).unwrap();
        assert_eq!((reference.show, reference.style), (Show::Sup(1), LINK));
        assert_eq!(style_of(text, "c *"), TASK);
        assert_eq!(style_of(text, "d*"), add(TASK, Mods::ITALIC));
        assert_eq!(style_of(text, "N"), Style::PLAIN);
        let parsed = parse(text, true);
        let jumps: Vec<(Range<usize>, Option<usize>)> = parsed
            .links
            .iter()
            .map(|l| (l.range.clone(), l.jump))
            .collect();
        let def = text.find("[^n]:").unwrap();
        assert_eq!(
            jumps,
            [
                (1..5, Some(text.find('N').unwrap())),
                (def..def + 5, Some(1))
            ]
        );
        for element in [1..5, 7..15, def..def + 5] {
            assert!(parsed.elements.contains(&element), "{element:?}");
        }
    }

    #[test]
    fn fragments_lead_to_their_line() {
        let body = "# Intro\ntext\n## Next *Part*\nx ^abc\n";
        assert_eq!(fragment_at(body, &Fragment::Heading("next part")), Some(16));
        assert_eq!(fragment_at(body, &Fragment::Heading("Intro")), Some(2));
        assert_eq!(fragment_at(body, &Fragment::Block("abc")), Some(28));
        assert_eq!(fragment_at(body, &Fragment::Heading("none")), None);
        assert_eq!(fragment_at(body, &Fragment::Block("zzz")), None);
        // Read as the index reads it: HTML kept, a line break one space.
        let body = "a <b>\nc\n---\n";
        assert_eq!(fragment_at(body, &Fragment::Heading("a <b> c")), Some(0));
    }

    /// A table's cells and column widths as drawn (step LT1): hidden
    /// markup takes no column; a short row has fewer cells (step TB5),
    /// a real empty one (`||`) is kept.
    #[test]
    fn tables_record_cells_and_widths() {
        let text = "> | a  | **bold** |\n> |:-|--:|\n> | `日本` |";
        let parsed = parse(text, true);
        let [table] = parsed.layout.tables.as_slice() else {
            panic!("one table");
        };
        assert_eq!(table.lines, 0..3);
        let cells: Vec<(usize, Vec<&str>)> = table
            .rows
            .iter()
            .map(|(line, cells)| (*line, cells.iter().map(|c| &text[c.clone()]).collect()))
            .collect();
        assert_eq!(cells, [(0, vec!["a", "**bold**"]), (2, vec!["`日本`"])]);
        let short = parse("| a | b | c |\n|-|-|-|\n| x |\n||  |\n| y | |\nz", true);
        let lens: Vec<usize> = short.layout.tables[0]
            .rows
            .iter()
            .map(|(_, c)| c.len())
            .collect();
        assert_eq!(lens, [3, 1, 2, 2, 1]);
        assert_eq!(table.widths, [4, 4]);
        // In a list, after a paragraph: its own lines.
        let text = "- x\n\n  | a |\n  |---|\n  | b |\nafter";
        let table = &parse(text, true).layout.tables[0];
        assert_eq!(table.lines, 2..5);
        assert_eq!(table.widths, [1]);
    }

    proptest! {
        /// Any text: the runs cover it in order, each non-empty, on char
        /// boundaries; a line break is never hidden or replaced.
        #[test]
        fn runs_cover_the_text(text in "([*_`#\\[\\]()|>~!\\\\ a\n\r-]|é|日){0,80}") {
            let mut at = 0;
            for run in runs(&text) {
                prop_assert_eq!(run.range.start, at);
                prop_assert!(run.range.start < run.range.end);
                prop_assert!(text.is_char_boundary(run.range.end));
                if run.show != Show::Text {
                    prop_assert!(!text[run.range.clone()].contains(['\n', '\r']));
                }
                at = run.range.end;
            }
            prop_assert_eq!(at, text.len());
        }

        /// Any text: every byte not shown as written lies in an element,
        /// so a cursor there reveals it (step LR1).
        #[test]
        fn hidden_bytes_lie_in_elements(text in "([*_`#\\[\\]()|>~!\\\\ a\n\r-]|é|日){0,80}") {
            let parsed = parse(&text, true);
            // Per byte: two elements' hidden markup can make one run. A
            // heading's `#`s are its line's markup, which the view reveals.
            for run in parsed.runs.iter().filter(|run| run.show != Show::Text) {
                for at in run.range.clone() {
                    let inside = parsed.elements.iter().any(|e| e.contains(&at))
                        || parsed.layout.lines.iter().any(|l| l.markup.contains(&at));
                    prop_assert!(inside, "{} outside {:?}", at, parsed.elements);
                }
            }
        }
    }
}
