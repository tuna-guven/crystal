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

use crate::md::bare::links as bare_links;
use crate::md::blocks::blocks;
use crate::md::callout::callout;
use crate::md::comment::hidden;
use crate::md::footnotes::{Inline, Numbers};
use crate::md::highlight::marks;
use crate::md::link::clickable;
use crate::md::notelink::note_link;
use crate::md::render::{CODE, HIGHLIGHT_BG, LINK, QUOTE_BAR, eq_ci, heading_mark};
use crate::md::tex::{Out, pieces};
use crate::md::{events, frontmatter, heading_text, math_fence};
use crate::notes::index::Fragment;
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

mod runs;

pub use measure::{cell_reach, drawn_width, line_end};
use pieces::{as_written, commented, linked_text, place, properties};
use runs::{Runs, add, code};
mod measure;
mod pieces;
#[cfg(test)]
mod tests;
