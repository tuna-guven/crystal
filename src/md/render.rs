//! The renderer (docs/design/dependencies.md, "Markdown renderer"): a
//! note's text to wrapped, styled lines for the pager.
//!
//! - **Markdown** (every note but `.txt`): pulldown-cmark events, a small
//!   subset drawn as text with styles: headings (an icon and color per
//!   level, their sections indented unless the readable column is on,
//!   decision 0052), emphasis, strong,
//!   strikethrough, inline code on a gray background, code blocks as a
//!   gray block (padded to their widest line, long lines wrapped inside
//!   it), lists (nested, numbered, task
//!   items), block quotes, rules, tables boxed with aligned columns, links
//!   (clickable, decision 0054, when
//!   `md::link::clickable` accepts the target, else with their address
//!   dimmed after them), Obsidian `[[links]]` (an `![[embed]]` too),
//!   images as `[image: alt]`, raw HTML dimmed and literal. A line break
//!   in the note stays a line break, as in Obsidian's reading view. Nothing is ever opened or followed here.
//! - **Line numbers:** each row records the number of the note line that
//!   starts on it, from the parser's source offsets (decision 0053),
//!   counting lines with text only (`model::lines`, decision 0055);
//!   wrapped rows, blanks and table borders have none.
//! - **Plain text** (`*.txt`, decision 0038):
//!   shown as written, wrapped, with no Markdown.
//!
//! Safety: the whole text is sanitized first (`md::safe`), then parsed.
//! Text the parser makes itself (entity and escape decoding: `&#27;` is
//! ESC) is sanitized again. Everything drawn comes from `SafeText` or from
//! fixed strings here, and the grid checks every cell once more.
//!
//! Memory: the sanitized text is one allocation; lines refer to it by byte
//! range and are kept flat (one run list, one line-start list), so a large
//! note costs little beyond its text. Nesting never recurses: containers
//! are a stack, and only the first `MAX_INDENT_LEVELS` levels indent.

use std::ops::Range;

use zeroize::Zeroizing;

use pulldown_cmark::{Alignment, CowStr, Event, HeadingLevel, LinkType, Tag, TagEnd};

use super::bare::{Bare, links};
use super::callout::{SECRET_LINE, callout};
use super::comment::{comments, hidden};
use super::footnotes::{Inline, Numbers, superscript};
use super::highlight::{Mark, marks};
use super::link::clickable;
use super::notelink::note_link;
use super::props::{Part, link, rows, widest};
use super::safe::{SafeText, sanitize};
use super::tex::{Out, pieces};
use super::{events, heading_text, math_fence, push_wiped};
use crate::model::lines;
use crate::ui::grid::{Color, Grid, Mods, Style, display_width};
#[cfg(test)]
use crate::ui::layout::Rect;
use crate::ui::wrap::{Span, wrap_each};

/// How a note is shown, from its title (decision 0038).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Markdown,
    Plain,
}

impl Kind {
    /// The type as it is shown after a name, dimmed (decision 0038).
    pub fn label(self) -> &'static str {
        match self {
            Self::Markdown => " · markdown",
            Self::Plain => " · text",
        }
    }
}

/// A title ending in `.txt` (any case) is plain text; every other note is
/// Markdown.
pub fn kind_of(title: &str) -> Kind {
    let bytes = title.as_bytes();
    if bytes.len() > 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".txt") {
        Kind::Plain
    } else {
        Kind::Markdown
    }
}

/// A name (`folder/title`) or title as it is shown and typed: without the
/// `.txt` that marks plain text in the vault, and its kind (decision
/// 0038). Only the title decides, so `work/.txt` stays Markdown.
pub fn shown(name: &str) -> (&str, Kind) {
    let title = name.rsplit_once('/').map_or(name, |(_, title)| title);
    match kind_of(title) {
        // kind_of saw more than 4 bytes ending in ASCII `.txt`: the cut
        // is a char boundary and leaves a non-empty title.
        Kind::Plain => (&name[..name.len() - 4], Kind::Plain),
        Kind::Markdown => (name, Kind::Markdown),
    }
}

/// Containers deeper than this still render, without more indent.
const MAX_INDENT_LEVELS: usize = 8;
/// Indent strings are slices of this.
const SPACES: &str = "                ";

const PLAIN: Style = Style::PLAIN;
const DIM: Style = Style::PLAIN.mods(Mods::DIM);
/// The background code stands out on: 256-color dark gray 236;
/// `ui::frame` writes it light yellow on a light theme (decision 0079).
pub const CODE_BG: Color = Color::Indexed(236);
/// Inline code and the inside of a code block's box: the terminal's own
/// yellow, light in dark themes and dark in light ones, so it reads on
/// either box.
pub const CODE: Style = Style::PLAIN.fg(Color::Yellow).bg(CODE_BG);
/// A quote's bar: Dracula's comment color (61).
pub const QUOTE_BAR: Style = Style::PLAIN.fg(Color::Indexed(61));
pub const LINK: Style = Style::PLAIN.fg(Color::Cyan).mods(Mods::UNDERLINED);
/// Highlighted text's background (MD13): dark olive 58, Obsidian's
/// yellow on a dark theme; `ui::frame` writes it light orange 222 on a
/// light one (decision 0079), apart from code's light yellow.
pub const HIGHLIGHT_BG: Color = Color::Indexed(58);

/// A heading's icon and style, per level (decision 0052); the editor's
/// live mode uses the same.
pub fn heading_mark(level: HeadingLevel) -> (&'static str, Style) {
    let (icon, color) = match level {
        HeadingLevel::H1 => ("◉ ", Color::Yellow),
        HeadingLevel::H2 => ("○ ", Color::Green),
        HeadingLevel::H3 => ("● ", Color::Red),
        HeadingLevel::H4 => ("✿ ", Color::Blue),
        HeadingLevel::H5 => ("◆ ", Color::Magenta),
        HeadingLevel::H6 => ("◇ ", Color::Cyan),
    };
    (icon, PLAIN.fg(color).mods(Mods::BOLD))
}

/// Where a run's text comes from.
#[derive(Clone)]
enum Text {
    /// A byte range of the sanitized note.
    Source(Range<usize>),
    /// A byte range of an extra sanitized piece (decoded by the parser).
    Extra(usize, Range<usize>),
    /// Fixed text from the renderer.
    Fixed(&'static str),
    /// A horizontal rule: `─` across the rest of the line.
    Rule,
}

#[derive(Clone)]
struct Run {
    text: Text,
    style: Style,
    /// The `[[link]]` this run belongs to (an index into `Page::links`).
    link: Option<u32>,
    /// The clickable link this run belongs to (an index into
    /// `Page::urls`).
    url: Option<u32>,
    /// Where in the sanitized note the run's text begins, for line
    /// numbers; `None` for what the renderer adds around the text
    /// (indents, markers, table borders and padding).
    at: Option<usize>,
}

/// A link as drawn: its row, first column and width, and what it is. A
/// click on its cells follows it (decision 0076).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clickable {
    pub y: u16,
    pub x: u16,
    pub columns: u16,
    pub target: LinkTarget,
}

/// What a drawn link leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    /// A `[[link]]`: an index into the page's links.
    Note(usize),
    /// A web link, opened by the terminal (Ctrl+click), never by Crystal:
    /// an index into the page's addresses (`Page::url`).
    Web(u32),
}

/// An Obsidian `[[link]]` on the page: its target as written (`name`,
/// `name#Heading`, `name#^id`, `#Heading`) and the first line it is on.
struct PageLink {
    target: Text,
    /// A Markdown link to a note (LK3, decision 0082): its target is a
    /// decoded path, resolved as such (`Notes::resolve_as`).
    markdown: bool,
    line: Option<usize>,
    /// A footnote's number instead (MD5): a reference's leads to its
    /// definition, a definition's back to the first reference.
    foot: Option<Foot>,
    /// Where a footnote leads: the other's first line.
    jump: Option<usize>,
    /// A hidden `[!secret]`'s line instead (MD11): its number, to show.
    secret: Option<usize>,
}

/// A footnote's number, drawn as a link within the page.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Foot {
    Reference(usize),
    Definition(usize),
}

impl PageLink {
    fn note(target: Text) -> Self {
        Self {
            target,
            markdown: false,
            line: None,
            foot: None,
            jump: None,
            secret: None,
        }
    }
}

/// An Obsidian block id: ` ^id` at the end of a paragraph or list item
/// (letters, digits and `-`). Returns where the marker starts (its space
/// included) and the id.
pub fn block_id(text: &str) -> Option<(usize, &str)> {
    let trimmed = text.trim_end();
    let caret = trimmed.rfind(" ^")?;
    let id = &trimmed[caret + 2..];
    let valid = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    valid.then(|| (trimmed[..caret].trim_end().len(), id))
}

/// `a` and `b` equal ignoring case, without lowercase copies.
pub fn eq_ci(a: &str, b: &str) -> bool {
    a.chars()
        .flat_map(char::to_lowercase)
        .eq(b.chars().flat_map(char::to_lowercase))
}

/// A rendered note: lines of styled runs over sanitized text. Holds note
/// text: no Debug, Display, Clone or Serialize.
pub struct Page {
    source: SafeText,
    extra: Vec<SafeText>,
    runs: Vec<Run>,
    /// Where each line starts in `runs`.
    line_starts: Vec<usize>,
    links: Vec<PageLink>,
    /// The targets of clickable links, each `clickable`.
    urls: Vec<Text>,
    /// Heading text (sanitized) and its line.
    headings: Vec<(Zeroizing<String>, usize)>,
    /// Block ids and their first line.
    blocks: Vec<(Zeroizing<String>, usize)>,
    /// The sections headings outside quotes and lists open, in order.
    sections: Vec<Section>,
    /// Each line's number in the note (from 1, as `model::lines` counts), 0
    /// for a line holding no note text, with `CONTINUES` set on a line
    /// that wraps on from the one above.
    numbers: Vec<u32>,
    /// Each line's fill after its text: the tint of the callout it is in
    /// (the innermost), to the right edge, as Obsidian draws a callout's
    /// box (CB3).
    fills: Vec<Option<Color>>,
}

/// Marks a line number as continued from the line above. A note holds at
/// most 8 MiB, so its line numbers never reach this bit.
const CONTINUES: u32 = 1 << 31;

/// A heading's section: the heading's line, its level (1 to 6), and the
/// line after its last one, where the next heading of the same or a
/// higher level starts (or the page ends). Folding hides `line + 1..end`.
/// A foldable callout (`[!type]-` or `+`, MD9) is one too: its title's
/// line, level 0, the line after its last.
#[derive(Clone, Copy)]
pub struct Section {
    pub line: usize,
    pub level: u8,
    pub end: usize,
    /// A callout's: whether it is folded at first (`-`).
    pub callout: Option<bool>,
}

crate::model::assert_not_impl!(Page: std::fmt::Debug, std::fmt::Display, Clone);

impl Page {
    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    fn line(&self, index: usize) -> &[Run] {
        let start = self.line_starts[index];
        let end = self
            .line_starts
            .get(index + 1)
            .copied()
            .unwrap_or(self.runs.len());
        &self.runs[start..end]
    }

    fn text_of<'a>(&'a self, text: &'a Text) -> &'a str {
        match text {
            Text::Source(r) => &self.source.as_str()[r.clone()],
            Text::Extra(i, r) => &self.extra[*i].as_str()[r.clone()],
            Text::Fixed(s) => s,
            Text::Rule => "",
        }
    }

    /// A clickable link's address (`LinkTarget::Web`), as drawn into the
    /// terminal's escape sequence.
    pub fn url(&self, index: u32) -> Option<&str> {
        self.urls.get(index as usize).map(|url| self.text_of(url))
    }

    /// The note line (from 1) that starts on line `index`, if one does:
    /// `None` for a wrapped line, a blank and a table border. Where the
    /// editor goes back to from the viewer (`Pager::top_line`); the pager
    /// copies by `note_line`.
    pub fn number(&self, index: usize) -> Option<u32> {
        self.numbers
            .get(index)
            .copied()
            .filter(|&n| n > 0 && n & CONTINUES == 0)
    }

    /// The note line (from 1) line `index` shows: the one starting on it,
    /// or the one a wrapped line continues. `None` for a line holding no
    /// note text (a blank, a table border).
    pub fn note_line(&self, index: usize) -> Option<u32> {
        self.numbers
            .get(index)
            .map(|&n| n & !CONTINUES)
            .filter(|&n| n > 0)
    }

    /// How many `[[links]]` the page has.
    pub fn link_count(&self) -> usize {
        self.links.len()
    }

    /// Link `index`'s target as written (sanitized).
    pub fn link_target(&self, index: usize) -> &str {
        self.text_of(&self.links[index].target)
    }

    /// Whether link `index` is a Markdown link to a note (LK3): its
    /// target a decoded path.
    pub fn link_markdown(&self, index: usize) -> bool {
        self.links[index].markdown
    }

    /// Whether link `index` is a footnote's number (MD5), and the line it
    /// leads to on this page: `Some(None)` for one that leads nowhere.
    pub fn footnote_jump(&self, index: usize) -> Option<Option<usize>> {
        let link = &self.links[index];
        link.foot.map(|_| link.jump)
    }

    /// The `[!secret]` link `index` shows (MD11), if it is a hidden
    /// secret's line.
    pub fn link_secret(&self, index: usize) -> Option<usize> {
        self.links[index].secret
    }

    /// The first line link `index` is drawn on.
    pub fn link_line(&self, index: usize) -> Option<usize> {
        self.links[index].line
    }

    /// The line of the first heading with this text, ignoring case.
    pub fn heading_line(&self, heading: &str) -> Option<usize> {
        self.headings
            .iter()
            .find(|(text, _)| eq_ci(text, heading))
            .map(|(_, line)| *line)
    }

    /// The sections, in page order.
    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    /// The line of the block with this id.
    pub fn block_line(&self, id: &str) -> Option<usize> {
        self.blocks
            .iter()
            .find(|(block, _)| block.as_str() == id)
            .map(|(_, line)| *line)
    }

    /// Draws line `index` at (x, y), at most `width` columns, with link
    /// `selected` (if any) reversed, and adds the links drawn to
    /// `clickable`. Returns the columns used.
    pub fn draw_line(
        &self,
        grid: &mut Grid,
        (x, y): (u16, u16),
        width: u16,
        index: usize,
        selected: Option<usize>,
        clickable: &mut Vec<Clickable>,
    ) -> u16 {
        let selected = selected.and_then(|s| u32::try_from(s).ok());
        let mut used = 0;
        for run in self.line(index) {
            let x = x.saturating_add(used);
            let room = width - used;
            let style = if run.link.is_some() && run.link == selected {
                run.style.mods(run.style.mods | Mods::REVERSED)
            } else {
                run.style
            };
            let columns = match run.text {
                Text::Rule => {
                    for i in 0..room {
                        grid.put_str(x + i, y, "─", style, 1);
                    }
                    room
                }
                ref text => grid.put_str(x, y, self.text_of(text), style, room),
            };
            // A clickable link's cells carry its target; the grid checks
            // it again.
            if let Some(url) = run.url.and_then(|u| self.urls.get(u as usize)) {
                let link = grid.add_link(self.text_of(url));
                grid.set_link(x, y, columns, link);
            }
            let target = match (run.link, run.url) {
                (Some(link), _) => Some(LinkTarget::Note(link as usize)),
                (None, Some(url)) => Some(LinkTarget::Web(url)),
                (None, None) => None,
            };
            if let Some(target) = target.filter(|_| columns > 0) {
                clickable.push(Clickable {
                    y,
                    x,
                    columns,
                    target,
                });
            }
            used += columns;
        }
        // A callout's tint to the right edge, after the text: the columns
        // returned stay the text's, so a fold's ` …` still follows it.
        if let Some(tint) = self.fills.get(index).copied().flatten() {
            let fill = Style::PLAIN.bg(tint);
            for i in used..width {
                grid.put_str(x.saturating_add(i), y, " ", fill, 1);
            }
        }
        used
    }

    /// Draws the lines from `scroll` down into `area`.
    #[cfg(test)]
    pub fn draw(&self, grid: &mut Grid, area: Rect, scroll: usize) {
        for (y, index) in (area.y..area.bottom()).zip(scroll..self.line_count()) {
            self.draw_line(grid, (area.x, y), area.width, index, None, &mut Vec::new());
        }
    }
}

/// Renders `text` as `kind` for `width` columns. The whole note is laid
/// out at once: an 8 MiB note of empty paragraphs is about 4 million lines
/// (about 140 MB of line data, numbers included), within the 2 GiB
/// memory budget. Accepted;
/// laying out only the visible part is the fix if it ever matters.
/// `indent_sections` indents each heading and its section two columns per
/// level; off in the readable column, so all text starts at its left edge.
#[cfg(test)]
pub fn render(text: &str, kind: Kind, width: u16, indent_sections: bool) -> Page {
    render_shown(text, kind, width, indent_sections, &[])
}

/// `render`, with the `[!secret]` callouts numbered in `shown` (from 0,
/// in order) drawn whole; every other one's body is one fixed line
/// (MD11).
pub fn render_shown(
    text: &str,
    kind: Kind,
    width: u16,
    indent_sections: bool,
    shown: &[usize],
) -> Page {
    let source = sanitize(text);
    let mut builder = Builder::new(&source, width);
    builder.indent_sections = indent_sections;
    builder.shown_secrets = shown.to_vec();
    match kind {
        Kind::Plain => {
            let all = 0..source.as_str().len();
            builder.content.push(Run {
                text: Text::Source(all),
                style: PLAIN,
                link: None,
                url: None,
                at: Some(0),
            });
            builder.flush();
        }
        Kind::Markdown => builder.markdown(),
    }
    let Builder {
        extra,
        runs,
        line_starts,
        page_links: mut links,
        urls,
        headings,
        blocks,
        mut sections,
        numbers,
        fills,
        ..
    } = builder;
    footnote_jumps(&mut links);
    // A section ends where the next heading of its level or higher starts.
    // A callout's end is its own, set where it ends.
    for i in 0..sections.len() {
        if sections[i].callout.is_some() {
            continue;
        }
        let level = sections[i].level;
        sections[i].end = sections[i + 1..]
            .iter()
            .find(|s| s.callout.is_none() && s.level <= level)
            .map_or(line_starts.len(), |s| s.line);
    }
    Page {
        source,
        extra,
        runs,
        line_starts,
        links,
        urls,
        headings,
        blocks,
        sections,
        numbers,
        fills,
    }
}

/// Where each footnote's number leads (MD5): a reference to its
/// definition's first line, a definition to its first reference's.
fn footnote_jumps(links: &mut [PageLink]) {
    // By number: the first reference's line, the definition's.
    let mut first: Vec<(Option<usize>, Option<usize>)> = Vec::new();
    for link in links.iter() {
        let (n, definition) = match link.foot {
            Some(Foot::Reference(n)) => (n, false),
            Some(Foot::Definition(n)) => (n, true),
            None => continue,
        };
        if first.len() <= n {
            first.resize(n + 1, (None, None));
        }
        let slot = if definition {
            &mut first[n].1
        } else {
            &mut first[n].0
        };
        if slot.is_none() {
            *slot = link.line;
        }
    }
    for link in links.iter_mut() {
        link.jump = match link.foot {
            Some(Foot::Reference(n)) => first.get(n).and_then(|f| f.1),
            Some(Foot::Definition(n)) => first.get(n).and_then(|f| f.0),
            None => None,
        };
    }
}

/// `style` on a callout's `tint` (CB3), unless it has a background of
/// its own (code, a highlight), which stands out on the tint.
fn on(style: Style, tint: Option<Color>) -> Style {
    match tint {
        Some(tint) if style.bg == Color::Default => style.bg(tint),
        _ => style,
    }
}

/// A container a line can be inside.
enum Container {
    /// A quote, its bar's style.
    Quote(Style),
    /// A callout (MD8): no bar, its rows on its tint (CB3).
    Callout(Color),
    /// A list: the next item's number, or `None` for bullets.
    List(Option<u64>),
    /// A list item: its marker, shown on the item's first line only.
    Item {
        marker: Run,
        width: u16,
        shown: bool,
    },
}

/// Builds a page over the sanitized text it borrows.
struct Builder<'s> {
    source: &'s SafeText,
    extra: Vec<SafeText>,
    runs: Vec<Run>,
    line_starts: Vec<usize>,
    width: u16,
    containers: Vec<Container>,
    /// The inline content of the block being built.
    content: Vec<Run>,
    /// Inline styles in effect (emphasis, links, code block, heading).
    styles: Vec<Style>,
    /// Link addresses to show at the end of each open link.
    links: Vec<Option<Text>>,
    /// For each open image, whether it is an `![[embed]]`, drawn as the
    /// note link it is (decision 0080).
    embeds: Vec<bool>,
    /// A blank line goes before the next block.
    blank: bool,
    /// The `[[link]]` being read, if any.
    current_link: Option<u32>,
    /// The clickable link being read, if any (an index into `urls`).
    current_url: Option<u32>,
    urls: Vec<Text>,
    page_links: Vec<PageLink>,
    headings: Vec<(Zeroizing<String>, usize)>,
    /// The heading being read: its text by `md::heading_text`.
    heading: Option<Zeroizing<String>>,
    /// The footnotes' numbers (MD5).
    footnotes: Numbers,
    /// The highlight marks (MD13).
    marks: Vec<Mark>,
    /// The comments (MD15), and whether the text being added is in one:
    /// left out.
    comments: Vec<Range<usize>>,
    hiding: bool,
    /// The bare links (MD17).
    bare: Vec<Bare>,
    /// The callout whose title is being read (MD8).
    title: Option<Title>,
    /// For each open quote, its section if it is a foldable callout.
    callouts: Vec<Option<usize>>,
    /// The `[!secret]` callouts drawn whole (MD11), by number; how many
    /// came so far; the hidden one being read: its quote's range, its
    /// number and where its body starts.
    shown_secrets: Vec<usize>,
    secrets: usize,
    secret: Option<(Range<usize>, usize, usize)>,
    /// The range of the event being read.
    range: Range<usize>,
    blocks: Vec<(Zeroizing<String>, usize)>,
    /// The table being read: drawn whole at its end, once every column's
    /// width is known.
    table: Option<Table>,
    /// Columns every line is indented by for the section it is in, before
    /// any quote or list prefix; always 0 without `indent_sections`.
    section_indent: u16,
    indent_sections: bool,
    sections: Vec<Section>,
    /// The start of the parser event being read.
    at: usize,
    /// Each row's line number in the note (from 1), 0 for none.
    numbers: Vec<u32>,
    /// The last number given to a row.
    last_number: u32,
    /// Numbers the sanitized note's lines, which keep the note's line
    /// breaks.
    lines: lines::Counter,
    /// Each row's fill (`Page::fills`).
    fills: Vec<Option<Color>>,
}

/// A callout's title being read (MD8): where it is written, its style,
/// the label drawn if it has no text, whether text of it was drawn and
/// its style pushed.
struct Title {
    title: Range<usize>,
    style: Style,
    /// The type's icon, before the title (CB3).
    icon: &'static str,
    label: Text,
    drawn: bool,
    styled: bool,
}

/// A table's cells as runs (rows of cells), held until the table ends.
struct Table {
    aligns: Vec<Alignment>,
    rows: Vec<Vec<Vec<Run>>>,
    /// How many rows are the header (0 or 1).
    head: usize,
}

/// A table's borders are slices of this (3 bytes a character).
pub const DASHES: &str = "────────────────";

/// The fewest columns a narrowed table column keeps for its text; with
/// less, the table is drawn unboxed.
const MIN_CELL: usize = 3;

/// Column widths for a boxed table with `room` columns for cell text, from
/// each column's `natural` width (its widest cell). If all fit, each keeps
/// its width. Else the columns that fit their share of what is left keep
/// theirs, and the wider ones split the rest evenly (the widest getting the
/// odd columns). `None` if that leaves one of them fewer than `MIN_CELL`.
pub fn fit_columns(natural: &[usize], room: usize) -> Option<Vec<usize>> {
    if natural.iter().sum::<usize>() <= room {
        return Some(natural.to_vec());
    }
    let mut order: Vec<usize> = (0..natural.len()).collect();
    order.sort_by_key(|&c| natural[c]);
    let mut widths = natural.to_vec();
    let mut left = room;
    for (i, &c) in order.iter().enumerate() {
        let wide = &order[i..];
        let share = left / wide.len();
        if natural[c] <= share {
            left -= natural[c];
            continue;
        }
        // This column and every wider one are over their share: they
        // split what is left.
        if share < MIN_CELL {
            return None;
        }
        let odd = left % wide.len();
        for (k, &c) in wide.iter().enumerate() {
            widths[c] = share + usize::from(k >= wide.len() - odd);
        }
        break;
    }
    Some(widths)
}

impl<'s> Builder<'s> {
    /// A section's indent of `columns`, or 0 without `indent_sections`.
    fn sectioned(&self, columns: u16) -> u16 {
        if self.indent_sections { columns } else { 0 }
    }

    fn new(source: &'s SafeText, width: u16) -> Self {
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

    fn text_of(&self, text: &Text) -> &str {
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
    fn properties(&mut self, inner: Range<usize>) {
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
    fn take_block_id(&mut self) {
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

    fn style(&self) -> Style {
        self.styles.last().copied().unwrap_or(PLAIN)
    }

    fn push_style(&mut self, f: impl FnOnce(Style) -> Style) {
        let style = f(self.style());
        self.styles.push(style);
    }

    fn pop_style(&mut self) {
        if self.styles.len() > 1 {
            self.styles.pop();
        }
    }

    /// Event text as a run: a range of the sanitized source if the parser
    /// borrowed it from there, else sanitized again on its own.
    fn text(&mut self, text: &CowStr<'_>) -> Text {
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
    fn footnote_link(&mut self, foot: Foot) -> Text {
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
    fn extra_text(&mut self, text: &str) -> Text {
        let safe = sanitize(text);
        let len = safe.as_str().len();
        self.extra.push(safe);
        Text::Extra(self.extra.len() - 1, 0..len)
    }

    /// Note text, or the renderer's text standing for it (a task box, an
    /// image's `[image: `): numbered by where it begins, or else by the
    /// event it comes from.
    fn add(&mut self, text: Text, style: Style) {
        let at = match &text {
            Text::Source(r) => r.start,
            _ => self.at,
        };
        self.add_at(text, style, Some(at));
    }

    /// Text the renderer adds around the note's (table borders, padding,
    /// separators): never numbered.
    fn decorate(&mut self, text: Text, style: Style) {
        self.add_at(text, style, None);
    }

    fn add_at(&mut self, text: Text, style: Style, at: Option<usize>) {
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

    fn markdown(&mut self) {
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

    /// A callout's first line (MD8): its `[!type]` and a fold sign left
    /// out, its title bold in the callout's color, or its type's label if
    /// it has none; the title ends with the line. Whether it took the
    /// event.
    fn callout_title(&mut self, event: &Event<'_>, range: &Range<usize>) -> bool {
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
    fn title_icon(&mut self) {
        if let Some(t) = &self.title {
            let (icon, style) = (t.icon, t.style);
            self.decorate(Text::Fixed(icon), style);
            self.decorate(Text::Fixed(" "), PLAIN);
        }
    }

    /// The callout title being read ends: its label if it had no text,
    /// after the icon if nothing of the title drew it.
    fn end_title(&mut self) {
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
    fn secret_line(&mut self, n: usize) {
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
    fn written(&mut self, range: Range<usize>) {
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
    fn piece(&mut self, range: Range<usize>) {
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
    fn part(&mut self, range: Range<usize>, hide: bool) {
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
    fn text_part(&mut self, range: Range<usize>) {
        if !range.is_empty() && !self.inline_footnote(&range) {
            let style = self.style();
            self.add(Text::Source(range), style);
        }
    }

    /// An inline footnote's markup (MD6) in the text event at `range`,
    /// drawn as `¹(text)`: the `^` ending the event is left out, its `[`
    /// becomes the number and a dimmed `(`, its `]` a dimmed `)`; the text
    /// between is dimmed. Whether it took the event.
    fn inline_footnote(&mut self, range: &Range<usize>) -> bool {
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

    fn event(&mut self, event: Event<'_>) {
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

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Paragraph | Tag::HtmlBlock => self.start_block(),
            Tag::TableHead | Tag::TableRow => {
                if matches!(tag, Tag::TableHead) {
                    self.push_style(|s| s.mods(s.mods | Mods::BOLD));
                }
                if let Some(t) = self.table.as_mut() {
                    t.rows.push(Vec::new());
                }
            }
            Tag::Heading { level, .. } => {
                self.start_block();
                let (icon, style) = heading_mark(level);
                let level = level as u8;
                // Only a heading outside quotes and lists opens a section:
                // it is drawn two columns per level in, and what follows
                // it two more. The icon is a hanging marker, so a wrapped
                // heading lines up under its text.
                if self.containers.is_empty() {
                    self.section_indent = self.sectioned(2 * u16::from(level - 1));
                    self.sections.push(Section {
                        line: self.line_starts.len(),
                        level,
                        end: 0,
                        callout: None,
                    });
                }
                self.containers.push(Container::Item {
                    marker: Run {
                        text: Text::Fixed(icon),
                        style,
                        link: None,
                        url: None,
                        at: None,
                    },
                    width: 2,
                    shown: false,
                });
                self.push_style(|_| style);
            }
            // A callout (MD8): its rows on its tint, no bar (CB3), its
            // first line its title (`callout_title`).
            Tag::BlockQuote(_) => {
                self.start_block();
                let found = callout(self.source.as_str(), self.at);
                self.containers.push(match &found {
                    Some(c) => Container::Callout(c.look.tint()),
                    None => Container::Quote(QUOTE_BAR),
                });
                // A foldable callout is a section, from its title's row.
                let fold = found.as_ref().and_then(|c| c.fold);
                self.callouts.push(fold.map(|open| {
                    self.sections.push(Section {
                        line: self.line_starts.len(),
                        level: 0,
                        end: 0,
                        callout: Some(!open),
                    });
                    self.sections.len() - 1
                }));
                // A `[!secret]` with a body: hidden unless shown (MD11).
                if let Some(c) = &found
                    && c.is_secret(self.source.as_str())
                    && let Some(body) = c.body(self.source.as_str(), self.range.end)
                {
                    let n = self.secrets;
                    self.secrets += 1;
                    if !self.shown_secrets.contains(&n) {
                        self.secret = Some((self.range.clone(), n, body.start));
                    }
                }
                if let Some(c) = found {
                    // An unknown type's name as written.
                    let label = match c.look.label {
                        Some(label) => Text::Fixed(label),
                        None => Text::Source(c.kind.clone()),
                    };
                    self.title = Some(Title {
                        title: c.title,
                        style: c.look.title(),
                        icon: c.look.icon,
                        label,
                        drawn: false,
                        styled: false,
                    });
                }
            }
            Tag::CodeBlock(_) => {
                self.start_block();
                self.push_style(|_| CODE);
            }
            Tag::List(first) => {
                self.start_block();
                self.containers.push(Container::List(first));
            }
            Tag::Item => {
                self.flush();
                let marker = match self.containers.last_mut() {
                    Some(Container::List(Some(n))) => {
                        let number = *n;
                        *n = n.saturating_add(1);
                        let safe = sanitize(&format!("{number}. "));
                        let len = safe.as_str().len();
                        self.extra.push(safe);
                        Text::Extra(self.extra.len() - 1, 0..len)
                    }
                    _ => Text::Fixed("• "),
                };
                let width = match &marker {
                    Text::Extra(i, _) => display_width(self.extra[*i].as_str()),
                    _ => 2,
                };
                self.containers.push(Container::Item {
                    marker: Run {
                        text: marker,
                        style: DIM,
                        link: None,
                        url: None,
                        at: None,
                    },
                    width: u16::try_from(width).unwrap_or(2).min(16),
                    shown: false,
                });
            }
            Tag::Table(aligns) => {
                self.start_block();
                self.table = Some(Table {
                    aligns,
                    rows: Vec::new(),
                    head: 0,
                });
            }
            Tag::TableCell => {}
            Tag::Emphasis => self.push_style(|s| s.mods(s.mods | Mods::ITALIC)),
            Tag::Strong => self.push_style(|s| s.mods(s.mods | Mods::BOLD)),
            Tag::Strikethrough => self.push_style(|s| s.mods(s.mods | Mods::CROSSED_OUT)),
            Tag::Superscript | Tag::Subscript => self.push_style(|s| s),
            Tag::Link {
                link_type,
                dest_url,
                ..
            } => {
                if let LinkType::WikiLink { .. } = link_type {
                    let target = self.text(&dest_url);
                    self.current_link = u32::try_from(self.page_links.len()).ok();
                    self.page_links.push(PageLink::note(target));
                }
                // A target that may be clickable is checked as the parser
                // decoded it, before sanitizing: an entity that decodes to
                // ESC (`&#27;`) is refused here. Its address is not shown.
                let wiki = matches!(link_type, LinkType::WikiLink { .. });
                if !wiki && clickable(&dest_url) {
                    let target = self.text(&dest_url);
                    self.current_url = u32::try_from(self.urls.len()).ok();
                    self.urls.push(target);
                }
                // A Markdown link naming a note (not another file type) is
                // a link to it, as a `[[link]]`, its address hidden (LK3).
                let address = !matches!(link_type, LinkType::Autolink | LinkType::Email);
                let note = (!wiki && address && self.current_url.is_none())
                    .then(|| note_link(&dest_url))
                    .flatten()
                    .filter(|l| !l.file);
                if let Some(note) = note {
                    let target = self.extra_text(&note.target);
                    self.current_link = u32::try_from(self.page_links.len()).ok();
                    let mut link = PageLink::note(target);
                    link.markdown = true;
                    self.page_links.push(link);
                }
                let shown = match link_type {
                    LinkType::Autolink | LinkType::Email | LinkType::WikiLink { .. } => None,
                    _ if dest_url.is_empty() || self.current_url.is_some() => None,
                    _ if self.current_link.is_some() => None,
                    _ => Some(self.text(&dest_url)),
                };
                self.links.push(shown);
                self.push_style(|s| LINK.mods(s.mods | Mods::UNDERLINED));
            }
            // An embed, `![[name]]`, is a link to the note, as the index
            // counts it; its note is not drawn here (0080).
            Tag::Image {
                link_type: link_type @ LinkType::WikiLink { .. },
                dest_url,
                title,
                id,
            } => {
                self.embeds.push(true);
                self.start(Tag::Link {
                    link_type,
                    dest_url,
                    title,
                    id,
                });
            }
            // `![text](note.md)` too: Obsidian embeds the note (LK3).
            Tag::Image {
                link_type,
                dest_url,
                title,
                id,
            } if !matches!(link_type, LinkType::Autolink | LinkType::Email)
                && note_link(&dest_url).is_some_and(|l| !l.file) =>
            {
                self.embeds.push(true);
                self.start(Tag::Link {
                    link_type,
                    dest_url,
                    title,
                    id,
                });
            }
            Tag::Image { .. } => {
                self.embeds.push(false);
                self.add(Text::Fixed("[image: "), DIM);
                self.links.push(None);
                self.push_style(|_| DIM);
            }
            // A footnote's definition, where it is written: its number
            // hangs as a list item's marker, a link back to its first
            // reference (MD5).
            Tag::FootnoteDefinition(label) => {
                self.start_block();
                let n = self.footnotes.number(&label).unwrap_or(0);
                let number = self.footnote_link(Foot::Definition(n));
                let width = display_width(self.text_of(&number));
                let mut link = self.current_link.take();
                // No reference names it: its number leads nowhere.
                if !self.footnotes.referenced(n) {
                    self.page_links.pop();
                    link = None;
                }
                if let Some(l) = link.and_then(|l| self.page_links.get_mut(l as usize)) {
                    l.line = Some(self.line_starts.len());
                }
                self.containers.push(Container::Item {
                    marker: Run {
                        text: number,
                        style: if link.is_some() { LINK } else { DIM },
                        link,
                        url: None,
                        at: None,
                    },
                    width: u16::try_from(width).unwrap_or(2).min(16),
                    shown: false,
                });
            }
            Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::MetadataBlock(_) => self.start_block(),
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => {
                self.take_block_id();
                self.flush();
                self.blank = true;
            }
            TagEnd::HtmlBlock => {
                self.flush();
                self.blank = true;
            }
            TagEnd::Table => {
                self.draw_table();
                self.blank = true;
            }
            TagEnd::Heading(level) => {
                self.pop_style();
                let text = self.heading.take().unwrap_or_default();
                self.headings.push((text, self.line_starts.len()));
                self.flush();
                // The icon's marker.
                self.containers.pop();
                if self.containers.is_empty() {
                    self.section_indent = self.sectioned(2 * u16::from(level as u8));
                }
                self.blank = true;
            }
            TagEnd::CodeBlock => {
                // The block's last line break ends it; it is not a line.
                if let Some(Run {
                    text: Text::Source(r),
                    ..
                }) = self.content.last_mut()
                    && self.source.as_str()[r.clone()].ends_with('\n')
                {
                    r.end -= 1;
                }
                self.pop_style();
                self.draw_code();
                self.blank = true;
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.containers.pop();
                if let Some(Some(i)) = self.callouts.pop() {
                    self.sections[i].end = self.line_starts.len();
                }
                self.blank = true;
            }
            TagEnd::List(_) => {
                self.flush();
                self.containers.pop();
                self.blank = true;
            }
            TagEnd::Item => {
                self.take_block_id();
                self.flush();
                self.containers.pop();
            }
            TagEnd::TableHead => {
                self.pop_style();
                if let Some(t) = self.table.as_mut() {
                    t.head = t.rows.len();
                }
            }
            TagEnd::TableRow => {}
            TagEnd::TableCell => {
                let cell = std::mem::take(&mut self.content);
                if let Some(row) = self.table.as_mut().and_then(|t| t.rows.last_mut()) {
                    row.push(cell);
                }
            }
            TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Superscript
            | TagEnd::Subscript => self.pop_style(),
            TagEnd::Link => {
                self.current_link = None;
                self.current_url = None;
                self.pop_style();
                if let Some(Some(url)) = self.links.pop() {
                    self.add(Text::Fixed(" ("), DIM);
                    // A reference link's address is written elsewhere in
                    // the note: number it by the link.
                    self.add_at(url, DIM, Some(self.at));
                    self.add(Text::Fixed(")"), DIM);
                }
            }
            TagEnd::Image if self.embeds.pop() == Some(true) => self.end(TagEnd::Link),
            TagEnd::Image => {
                self.pop_style();
                self.links.pop();
                self.add(Text::Fixed("]"), DIM);
            }
            TagEnd::FootnoteDefinition => {
                self.flush();
                self.containers.pop();
                self.blank = true;
            }
            TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition
            | TagEnd::MetadataBlock(_) => {
                self.flush();
                self.blank = true;
            }
        }
    }

    /// Draws the table read so far, boxed: every column as wide as its
    /// widest cell, cells padded by their column's alignment with one
    /// blank on each side, a border around the table and a rule between
    /// rows (`┌─┬─┐`, `│`, `├─┼─┤`, `└─┴─┘`). A table wider than the
    /// screen is narrowed by `fit_columns`: each cell wraps inside its
    /// column, a row is as tall as its tallest cell, and shorter cells are
    /// padded. Only if a column would keep fewer than `MIN_CELL` columns is
    /// the table drawn unpadded and unboxed, each row wrapping like a
    /// paragraph, `│` between cells, under a full-width rule after the
    /// header. Cells keep their runs (styles, `[[links]]`); padding and
    /// borders are fixed text, so no note text is copied.
    fn draw_table(&mut self) {
        let Some(table) = self.table.take() else {
            return;
        };
        let columns = table.rows.iter().map(Vec::len).max().unwrap_or(0);
        if columns == 0 {
            return;
        }
        let mut natural = vec![0; columns];
        for row in &table.rows {
            for (width, cell) in natural.iter_mut().zip(row) {
                *width = (*width).max(self.cell_width(cell));
            }
        }
        let screen = match self.prefix_width() {
            w if w >= self.width => self.width,
            w => self.width - w,
        };
        // `│ ` before each cell, ` ` after it, and the closing `│`.
        let widths = usize::from(screen)
            .checked_sub(3 * columns + 1)
            .and_then(|room| fit_columns(&natural, room));
        let Some(widths) = widths else {
            self.draw_wrapped_table(table, columns);
            return;
        };
        let rows = table.rows.len();
        self.border(&widths, "┌─", "─┬─", "─┐");
        for (i, row) in table.rows.into_iter().enumerate() {
            // Each cell as lines of its column's width.
            let mut cells = row.into_iter();
            let mut lines: Vec<std::vec::IntoIter<Vec<Run>>> = Vec::with_capacity(columns);
            for &width in &widths {
                let cell = cells.next().unwrap_or_default();
                let mut wrapped = if cell.is_empty() {
                    Vec::new()
                } else if self.cell_width(&cell) <= width {
                    vec![cell]
                } else {
                    // At most the screen's width, so it fits a u16.
                    let room = u16::try_from(width).unwrap_or(u16::MAX);
                    self.wrap_runs(&cell, room)
                };
                for line in &mut wrapped {
                    self.trim_end(line);
                }
                lines.push(wrapped.into_iter());
            }
            let height = lines.iter().map(ExactSizeIterator::len).max().unwrap_or(0);
            for _ in 0..height.max(1) {
                for (c, &width) in widths.iter().enumerate() {
                    self.decorate(Text::Fixed(if c == 0 { "│ " } else { " │ " }), QUOTE_BAR);
                    let line = lines[c].next().unwrap_or_default();
                    let room = width.saturating_sub(self.cell_width(&line));
                    let before = match table.aligns.get(c) {
                        Some(Alignment::Right) => room,
                        Some(Alignment::Center) => room / 2,
                        _ => 0,
                    };
                    self.repeat(SPACES, before, PLAIN);
                    self.content.extend(line);
                    self.repeat(SPACES, room - before, PLAIN);
                }
                self.decorate(Text::Fixed(" │"), QUOTE_BAR);
                self.flush();
            }
            if i + 1 < rows {
                self.border(&widths, "├─", "─┼─", "─┤");
            }
        }
        self.border(&widths, "└─", "─┴─", "─┘");
    }

    /// One border line of a boxed table: `left`, then each column's
    /// dashes, `mid` between columns, and `right`.
    fn border(
        &mut self,
        widths: &[usize],
        left: &'static str,
        mid: &'static str,
        right: &'static str,
    ) {
        for (c, &width) in widths.iter().enumerate() {
            self.decorate(Text::Fixed(if c == 0 { left } else { mid }), QUOTE_BAR);
            self.repeat(DASHES, width, QUOTE_BAR);
        }
        self.decorate(Text::Fixed(right), QUOTE_BAR);
        self.flush();
    }

    /// A table wider than the screen: rows wrap like paragraphs, cells
    /// parted by `│`, a full-width rule under the header.
    fn draw_wrapped_table(&mut self, table: Table, columns: usize) {
        for (i, row) in table.rows.into_iter().enumerate() {
            if i == table.head && i > 0 {
                self.decorate(Text::Rule, QUOTE_BAR);
                self.flush();
            }
            // A short row still gets its `│`s, as in a boxed table.
            let mut cells = row.into_iter();
            for c in 0..columns {
                if c > 0 {
                    self.decorate(Text::Fixed(" │ "), QUOTE_BAR);
                }
                self.content.extend(cells.next().unwrap_or_default());
            }
            self.flush();
        }
    }

    /// The columns `cell` takes on screen.
    fn cell_width(&self, cell: &[Run]) -> usize {
        cell.iter()
            .map(|run| display_width(self.text_of(&run.text)))
            .sum()
    }

    /// `count` characters of `fill` (one-character-wide, all the same).
    fn repeat(&mut self, fill: &'static str, mut count: usize, style: Style) {
        let char_len = fill.len() / fill.chars().count();
        let most = fill.chars().count();
        while count > 0 {
            let n = count.min(most);
            self.decorate(Text::Fixed(&fill[..n * char_len]), style);
            count -= n;
        }
    }

    /// Before a new block: finish the one in progress, and leave a blank
    /// line after the previous block if it asked for one.
    fn start_block(&mut self) {
        self.flush();
        if self.blank && !self.line_starts.is_empty() {
            self.new_row(None);
            self.blank_prefix();
        }
        self.blank = false;
    }

    /// A blank row in a callout (CB3): no bar or marker, only the tints
    /// of the callouts it is in, each from its own column, so the
    /// callout's box has no gap. Markers are left unshown.
    fn blank_prefix(&mut self) {
        if self.prefix_width() >= self.width {
            return;
        }
        let mut tint: Option<Color> = None;
        let mut runs = Vec::new();
        let mut blank = |width: u16, tint: Option<Color>| {
            if width > 0 {
                runs.push(Run {
                    text: Text::Fixed(&SPACES[..usize::from(width)]),
                    style: on(PLAIN, tint),
                    link: None,
                    url: None,
                    at: None,
                });
            }
        };
        blank(self.section_indent, None);
        for container in self.containers.iter().take(MAX_INDENT_LEVELS) {
            match container {
                Container::Quote(_) => blank(2, tint),
                Container::Callout(t) => {
                    tint = Some(*t);
                    blank(2, tint);
                }
                Container::List(_) => {}
                Container::Item { width, .. } => blank(*width, tint),
            }
        }
        if tint.is_some() {
            self.runs.extend(runs);
            if let Some(fill) = self.fills.last_mut() {
                *fill = tint;
            }
        }
    }

    /// The prefix of the next line (quote bars, list markers or their
    /// indent), its width and the innermost callout's tint, which every
    /// part after that callout's column is on (CB3). Marks item markers
    /// as shown.
    fn prefix(&mut self) -> (Vec<Run>, u16, Option<Color>) {
        let mut tint: Option<Color> = None;
        let mut runs = Vec::new();
        let mut width = self.section_indent;
        if width > 0 {
            runs.push(Run {
                text: Text::Fixed(&SPACES[..usize::from(width)]),
                style: PLAIN,
                link: None,
                url: None,
                at: None,
            });
        }
        for container in self.containers.iter_mut().take(MAX_INDENT_LEVELS) {
            match container {
                Container::Quote(bar) => {
                    runs.push(Run {
                        text: Text::Fixed("│ "),
                        style: on(*bar, tint),
                        link: None,
                        url: None,
                        at: None,
                    });
                    width += 2;
                }
                Container::Callout(t) => {
                    tint = Some(*t);
                    runs.push(Run {
                        text: Text::Fixed("  "),
                        style: on(PLAIN, tint),
                        link: None,
                        url: None,
                        at: None,
                    });
                    width += 2;
                }
                Container::List(_) => {}
                Container::Item {
                    marker,
                    width: w,
                    shown,
                } => {
                    if *shown {
                        runs.push(Run {
                            text: Text::Fixed(&SPACES[..usize::from(*w)]),
                            style: on(PLAIN, tint),
                            link: None,
                            url: None,
                            at: None,
                        });
                    } else {
                        let mut marker = marker.clone();
                        marker.style = on(marker.style, tint);
                        runs.push(marker);
                        *shown = true;
                    }
                    width += *w;
                }
            }
        }
        (runs, width, tint)
    }

    /// Wraps the block's content into lines.
    fn flush(&mut self) {
        if self.content.is_empty() {
            return;
        }
        let content = std::mem::take(&mut self.content);
        // A rule is one line, whatever the width.
        let lines = if matches!(
            content.first(),
            Some(Run {
                text: Text::Rule,
                ..
            })
        ) {
            vec![content]
        } else {
            self.wrap_runs(&content, self.room())
        };
        self.emit_rows(lines);
    }

    /// The columns for text beside the prefix.
    fn room(&self) -> u16 {
        match self.prefix_width() {
            // No room for text beside the indent: no indent.
            w if w >= self.width => self.width.max(1),
            w => self.width - w,
        }
    }

    /// Writes wrapped lines as rows, each after the prefix.
    fn emit_rows(&mut self, lines: Vec<Vec<Run>>) {
        let indent = self.prefix_width() < self.width;
        for line in lines {
            let (prefix, _, tint) = self.prefix();
            let number = self.line_starts.len();
            for run in &line {
                if let Some(link) = run.link.and_then(|l| self.page_links.get_mut(l as usize)) {
                    link.line.get_or_insert(number);
                }
            }
            let at = line.iter().find_map(|r| r.at);
            self.new_row(at);
            if indent {
                self.runs.extend(prefix);
                // In a callout: its text on the tint, and the tint on to
                // the right edge (`Page::fills`).
                if let Some(fill) = self.fills.last_mut() {
                    *fill = tint;
                }
                self.runs.extend(line.into_iter().map(|run| Run {
                    style: on(run.style, tint),
                    ..run
                }));
            } else {
                self.runs.extend(line);
            }
        }
    }

    /// Draws the code block read so far as a gray block: each line after
    /// a gray space and padded to the widest line plus one, so the block
    /// is one gray rectangle; an empty block is one gray row. The padding
    /// is fixed text and never numbered, and there are no extra rows, so
    /// each row keeps its code line's number. A line wider than the screen
    /// wraps inside the block; only with fewer than `MIN_CELL` columns for
    /// code is the block drawn unpadded, each line wrapped.
    fn draw_code(&mut self) {
        let content = std::mem::take(&mut self.content);
        let lines = self.split_lines(content);
        let widest = lines.iter().map(|l| self.cell_width(l)).max().unwrap_or(0);
        // A gray space before each line and after the widest.
        let inner = match usize::from(self.room()).checked_sub(2) {
            Some(most) if widest <= most => Some(widest),
            Some(most) if most >= MIN_CELL => Some(most),
            _ => None,
        };
        if let Some(inner) = inner {
            for line in lines {
                let parts = if self.cell_width(&line) <= inner {
                    vec![line]
                } else {
                    // At most the screen's width, so it fits a u16.
                    let room = u16::try_from(inner).unwrap_or(u16::MAX);
                    let mut parts = self.wrap_runs(&line, room);
                    for part in &mut parts {
                        self.trim_end(part);
                    }
                    parts
                };
                for part in parts {
                    let pad = inner.saturating_sub(self.cell_width(&part));
                    self.decorate(Text::Fixed(" "), CODE);
                    self.content.extend(part);
                    self.repeat(SPACES, pad + 1, CODE);
                    self.flush();
                }
            }
            return;
        }
        let room = self.room();
        let mut wrapped = Vec::new();
        for line in lines {
            if line.is_empty() {
                wrapped.push(line);
            } else {
                wrapped.extend(self.wrap_runs(&line, room));
            }
        }
        self.emit_rows(wrapped);
    }

    /// `content` cut at its line breaks (dropped) into lines of runs,
    /// each a range of a run's text, numbered by where it begins.
    fn split_lines(&self, content: Vec<Run>) -> Vec<Vec<Run>> {
        let mut lines = Vec::new();
        let mut line = Vec::new();
        for run in content {
            let (Text::Source(r) | Text::Extra(_, r)) = &run.text else {
                line.push(run);
                continue;
            };
            let mut start = r.start;
            for (i, part) in self.text_of(&run.text).split('\n').enumerate() {
                if i > 0 {
                    lines.push(std::mem::take(&mut line));
                }
                if !part.is_empty() {
                    let range = start..start + part.len();
                    let text = match &run.text {
                        Text::Extra(e, _) => Text::Extra(*e, range),
                        _ => Text::Source(range),
                    };
                    // As in `wrap_runs`: note text by where this part is.
                    let at = match &run.text {
                        Text::Source(r) if run.at == Some(r.start) => Some(start),
                        _ => run.at,
                    };
                    line.push(Run {
                        text,
                        at,
                        ..run.clone()
                    });
                }
                start += part.len() + 1;
            }
        }
        lines.push(line);
        lines
    }

    /// `content` wrapped to `room` columns: lines of runs, each a piece
    /// of a run of `content` with its style, link and number.
    fn wrap_runs(&self, content: &[Run], room: u16) -> Vec<Vec<Run>> {
        // Spans for wrap, each with where its text comes from.
        let mut spans: Vec<(usize, Span<'_>)> = Vec::new();
        let mut origin: Vec<&Run> = Vec::new();
        for run in content {
            let before = spans.len();
            match &run.text {
                Text::Source(r) => self.source.spans_in(r.clone(), run.style, &mut spans),
                Text::Extra(i, r) => self.extra[*i].spans_in(r.clone(), run.style, &mut spans),
                Text::Fixed(s) => spans.push((
                    0,
                    Span {
                        text: s,
                        style: run.style,
                    },
                )),
                Text::Rule => spans.push((
                    0,
                    Span {
                        text: "",
                        style: run.style,
                    },
                )),
            }
            origin.extend(std::iter::repeat_n(run, spans.len() - before));
        }
        let only: Vec<Span<'_>> = spans.iter().map(|(_, s)| *s).collect();
        let mut lines: Vec<Vec<Run>> = Vec::new();
        wrap_each(&only, room, |line| {
            let runs = line
                .iter()
                .map(|piece| {
                    let (offset, _) = spans[piece.span];
                    let run = origin[piece.span];
                    let text = match &run.text {
                        Text::Source(_) => {
                            Text::Source(offset + piece.range.start..offset + piece.range.end)
                        }
                        Text::Extra(i, _) => {
                            Text::Extra(*i, offset + piece.range.start..offset + piece.range.end)
                        }
                        Text::Fixed(s) => Text::Fixed(&s[piece.range.clone()]),
                        Text::Rule => Text::Rule,
                    };
                    // Note text numbered by where it is: by where this
                    // piece of it is. Else (a reference link's address)
                    // as the whole run.
                    let at = match &run.text {
                        Text::Source(r) if run.at == Some(r.start) => {
                            Some(offset + piece.range.start)
                        }
                        _ => run.at,
                    };
                    Run {
                        text,
                        style: only[piece.span].style,
                        link: run.link,
                        url: run.url,
                        at,
                    }
                })
                .collect();
            lines.push(runs);
        });
        lines
    }

    /// Drops the spaces at the end of `line`: wrap lets the spaces it
    /// breaks at hang past the width, which would push a cell's border.
    fn trim_end(&self, line: &mut Vec<Run>) {
        while let Some(run) = line.last_mut() {
            let text = self.text_of(&run.text);
            let kept = text.trim_end_matches(' ').len();
            if kept == text.len() {
                return;
            }
            match &mut run.text {
                Text::Source(r) | Text::Extra(_, r) => r.end = r.start + kept,
                Text::Fixed(s) => *s = &s[..kept],
                Text::Rule => return,
            }
            if kept > 0 {
                return;
            }
            line.pop();
        }
    }

    /// Starts a row at the end of the runs. `at` is where its first note
    /// text begins: the row is numbered with that text's line if no
    /// earlier row was; a row going on with the last numbered line is
    /// marked `CONTINUES`; a row with no note text (a blank, a border),
    /// on a blank line (spaces in code), or going back to an earlier line,
    /// has none.
    fn new_row(&mut self, at: Option<usize>) {
        let number = match at.and_then(|at| self.lines.number(self.source.as_str(), at)) {
            Some(line) if line > self.last_number => {
                self.last_number = line;
                line
            }
            Some(line) if line == self.last_number => line | CONTINUES,
            _ => 0,
        };
        self.line_starts.push(self.runs.len());
        self.numbers.push(number);
        self.fills.push(None);
    }

    /// The prefix width, without marking markers as shown.
    fn prefix_width(&self) -> u16 {
        self.section_indent
            + self
                .containers
                .iter()
                .take(MAX_INDENT_LEVELS)
                .map(|c| match c {
                    Container::Quote(_) | Container::Callout(_) => 2,
                    Container::List(_) => 0,
                    Container::Item { width, .. } => *width,
                })
                .sum::<u16>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::grid::is_forbidden;

    /// The rendered rows as text, trailing spaces trimmed.
    fn rows(source: &str, kind: Kind, width: u16) -> Vec<String> {
        page_rows(&render(source, kind, width, true), width)
    }

    /// Rows of `source` at 60 columns, the secrets in `shown` shown.
    fn md_shown(source: &str, shown: &[usize]) -> Vec<String> {
        page_rows(&render_shown(source, Kind::Markdown, 60, true, shown), 60)
    }

    fn page_rows(page: &Page, width: u16) -> Vec<String> {
        let height = u16::try_from(page.line_count()).unwrap();
        let mut grid = Grid::new(width, height);
        let area = grid.area();
        page.draw(&mut grid, area, 0);
        (0..height)
            .map(|y| {
                let line: String = (0..width)
                    .map(|x| grid.cell(x, y).unwrap().symbol())
                    .collect();
                line.trim_end().to_owned()
            })
            .collect()
    }

    fn md(source: &str, width: u16) -> Vec<String> {
        rows(source, Kind::Markdown, width)
    }

    #[test]
    fn kinds() {
        assert_eq!(kind_of("todo.txt"), Kind::Plain);
        assert_eq!(kind_of("Notes.TXT"), Kind::Plain);
        assert_eq!(kind_of(".txt"), Kind::Markdown);
        assert_eq!(kind_of("v1.2 plan"), Kind::Markdown);
        assert_eq!(kind_of("roadmap"), Kind::Markdown);
        assert_eq!(kind_of("日本.txt"), Kind::Plain);
    }

    /// The shown name drops only the title's `.txt`.
    #[test]
    fn shown_names() {
        assert_eq!(shown("todo.txt"), ("todo", Kind::Plain));
        assert_eq!(shown("work/Notes.TXT"), ("work/Notes", Kind::Plain));
        assert_eq!(shown("work/日本.txt"), ("work/日本", Kind::Plain));
        assert_eq!(shown("work/.txt"), ("work/.txt", Kind::Markdown));
        assert_eq!(shown("a.txt/plan"), ("a.txt/plan", Kind::Markdown));
        assert_eq!(shown("Linux Kernel"), ("Linux Kernel", Kind::Markdown));
        assert_eq!(Kind::Plain.label(), " · text");
        assert_eq!(Kind::Markdown.label(), " · markdown");
    }

    #[test]
    fn paragraphs_wrap_with_a_blank_line_between() {
        // A line break in the note stays one.
        assert_eq!(
            md("one two three\nfour\n\nnext one", 10),
            ["one two", "three", "four", "", "next one"]
        );
    }

    #[test]
    fn headings_and_emphasis() {
        assert_eq!(
            md("# Title\n\nSome *it* and **bold**.\n\n## Sub", 30),
            ["◉ Title", "", "  Some it and bold.", "", "  ○ Sub"]
        );
        let page = render("**b** *i* ~~s~~ `c`", Kind::Markdown, 20, true);
        let styles: Vec<Style> = page.line(0).iter().map(|r| r.style).collect();
        assert!(styles.iter().any(|s| s.mods.contains(Mods::BOLD)));
        assert!(styles.iter().any(|s| s.mods.contains(Mods::ITALIC)));
        assert!(styles.iter().any(|s| s.mods.contains(Mods::CROSSED_OUT)));
        assert!(styles.contains(&CODE));
        assert_eq!(CODE.bg, CODE_BG);
    }

    #[test]
    fn lists_nest_and_number() {
        assert_eq!(
            md("- one\n- two\n  - deep\n- three", 20),
            ["• one", "• two", "  • deep", "• three"]
        );
        assert_eq!(md("3. c\n4. d", 20), ["3. c", "4. d"]);
        assert_eq!(
            md("- [ ] todo\n- [x] done", 20),
            ["• [ ] todo", "• [x] done"]
        );
        // A long item wraps under its own text, not under the bullet.
        assert_eq!(md("- aaa bbb ccc", 9), ["• aaa bbb", "  ccc"]);
    }

    #[test]
    fn quotes_code_and_rules() {
        assert_eq!(md("> quoted\n> text", 20), ["│ quoted", "│ text"]);
        assert_eq!(md("> a\n>> b", 20), ["│ a", "", "│ │ b"]);
        assert_eq!(
            md("```\nfn x() {\n    y\n}\n```", 20),
            [" fn x() {", "     y", " }"]
        );
        // An empty block is one gray row.
        assert_eq!(md("```\n```", 20), [""]);
        assert_eq!(md("```\nx\n```", 3), [" x"]);
        // A line too wide wraps inside the block, which stays a gray
        // rectangle to its last column; the line keeps one number.
        let wide = "```\nab cd ef\n```";
        assert_eq!(md(wide, 7), [" ab cd", " ef"]);
        assert_eq!(numbers(wide, Kind::Markdown, 7), [1, 0]);
        let page = render(wide, Kind::Markdown, 7, true);
        let mut grid = Grid::new(7, 2);
        let area = grid.area();
        page.draw(&mut grid, area, 0);
        assert_eq!(grid.cell(6, 1).unwrap().style(), CODE);
        // In lists and quotes, after their prefix.
        assert_eq!(md("- a\n\n  ```\n  xy\n  ```", 20), ["• a", "", "   xy"]);
        assert_eq!(md("> ```\n> ab cd ef\n> ```", 9), ["│  ab cd", "│  ef"]);
        // With fewer than `MIN_CELL` columns for code: unpadded.
        assert_eq!(md("```\nab cd\n```", 4), ["ab", "cd"]);
        // A short line is gray to the block's edge: space, code, padding.
        let page = render("```\nab\nc\n```", Kind::Markdown, 20, true);
        let styles: Vec<Style> = page.line(1).iter().map(|r| r.style).collect();
        assert_eq!(styles, [CODE, CODE, CODE]);
        assert_eq!(md("a\n\n---\n\nb", 5), ["a", "", "─────", "", "b"]);
    }

    #[test]
    fn links_images_html_tables() {
        assert_eq!(
            md("see [site](https://x.org) and <https://y.org>", 60),
            ["see site and https://y.org"]
        );
        assert_eq!(md("[[Roadmap]] and [[work/a|A]]", 40), ["Roadmap and A"]);
        assert_eq!(md("![a cat](cat.png)", 40), ["[image: a cat]"]);
        assert_eq!(md("<b>raw</b>", 40), ["<b>raw</b>"]);
        assert_eq!(
            md("| a | b |\n|---|---|\n| 1 | 2 |", 40),
            [
                "┌───┬───┐",
                "│ a │ b │",
                "├───┼───┤",
                "│ 1 │ 2 │",
                "└───┴───┘"
            ]
        );
    }

    /// Columns line up whatever the cells' lengths, by display width (a
    /// wide character, a spelled-out escape), with the header's alignment;
    /// a rule parts every two rows, and the box closes every row.
    #[test]
    fn tables_line_up() {
        let table = "| Name | Qty | Note |\n|:--|--:|:-:|\n| apple | 3 | ok |\n| 日本 | 120 | x |";
        assert_eq!(
            md(table, 60),
            [
                "┌───────┬─────┬──────┐",
                "│ Name  │ Qty │ Note │",
                "├───────┼─────┼──────┤",
                "│ apple │   3 │  ok  │",
                "├───────┼─────┼──────┤",
                "│ 日本  │ 120 │  x   │",
                "└───────┴─────┴──────┘"
            ]
        );
        assert_eq!(
            md("| a | b |\n|---|---|\n| x\u{1b}y | 2 |", 40),
            [
                "┌────────────┬───┐",
                "│ a          │ b │",
                "├────────────┼───┤",
                "│ x<U+001B>y │ 2 │",
                "└────────────┴───┘"
            ]
        );
        // A short row gets empty cells; the header is bold, the border
        // is not. Line 1 is the header: `│ `, then its first cell.
        let page = render("| a | b |\n|---|---|\n| 1 |", Kind::Markdown, 40, true);
        assert!(!page.line(1)[0].style.mods.contains(Mods::BOLD));
        assert!(page.line(1)[1].style.mods.contains(Mods::BOLD));
        assert_eq!(
            md("| a | b |\n|---|---|\n| 1 |", 40),
            [
                "┌───┬───┐",
                "│ a │ b │",
                "├───┼───┤",
                "│ 1 │   │",
                "└───┴───┘"
            ]
        );
    }

    /// A `[[link]]` in a cell is found on its row (under the top border
    /// and the header's rule), and a table that cannot keep `MIN_CELL`
    /// columns a cell is unboxed, its rows wrapping instead of being cut.
    #[test]
    fn table_links_and_wide_rows() {
        let page = render(
            "| a | b |\n|---|---|\n| [[plan]] | x |",
            Kind::Markdown,
            40,
            true,
        );
        assert_eq!(page.link_target(0), "plan");
        assert_eq!(page.link_line(0), Some(3));
        // `│ a │ b │` is 9 columns: boxed at 9, unboxed at 8.
        let table = "| a | b |\n|---|---|\n| 1 | 2 |";
        assert_eq!(md(table, 9)[0], "┌───┬───┐");
        assert_eq!(md(table, 8), ["a │ b", "────────", "1 │ 2"]);
        let rows = md("| aaaa bbbb | cccc |\n|---|---|\n| 1 | 2 |", 8);
        assert_eq!(rows, ["aaaa", "bbbb │", "cccc", "────────", "1 │ 2"]);
        // Unboxed, a cell longer than the screen pads nothing.
        let long = format!("| {} | b |\n|---|---|\n| 1 | 2 |", "x".repeat(100));
        let rows = md(&long, 8);
        assert_eq!(rows[rows.len() - 2..], ["─".repeat(8), "1 │ 2".to_owned()]);
        assert!(rows.iter().all(|r| !r.is_empty()), "{rows:?}");
        // Boxed, it wraps inside its column.
        let rows = md(&long, 40);
        assert_eq!(rows[1], format!("│ {} │ b │", "x".repeat(32)));
        assert_eq!(rows[4], format!("│ {:<32} │   │", "x".repeat(4)));
        assert_eq!(rows[6], format!("│ 1{} │ 2 │", " ".repeat(31)));
    }

    /// A table wider than the screen stays boxed: the narrow column keeps
    /// its width, the wide one wraps at its spaces inside the box, and the
    /// other cells of the row are padded down to its height. Only the
    /// first row of each table row is numbered.
    #[test]
    fn narrow_tables_wrap_inside_the_box() {
        let table = "| Name | Note |\n|---|--:|\n| apple | red and round fruit |\n| fig | ok |";
        assert_eq!(
            md(table, 21),
            [
                "┌───────┬───────────┐",
                "│ Name  │      Note │",
                "├───────┼───────────┤",
                "│ apple │   red and │",
                "│       │     round │",
                "│       │     fruit │",
                "├───────┼───────────┤",
                "│ fig   │        ok │",
                "└───────┴───────────┘"
            ]
        );
        assert_eq!(
            numbers(table, Kind::Markdown, 21),
            [0, 1, 0, 2, 0, 0, 0, 3, 0]
        );
        // Every row fits, at every width down to the unboxed fallback.
        for width in 1..60 {
            assert_fits(&render(table, Kind::Markdown, width, true), width).unwrap();
        }
    }

    /// Columns that fit their share keep their width; the wider ones split
    /// the rest, the widest taking the odd column; under `MIN_CELL`, none.
    #[test]
    fn columns_share_the_room() {
        assert_eq!(fit_columns(&[3, 4], 10), Some(vec![3, 4]));
        assert_eq!(fit_columns(&[5, 19], 14), Some(vec![5, 9]));
        assert_eq!(fit_columns(&[2, 10, 20], 13), Some(vec![2, 5, 6]));
        assert_eq!(fit_columns(&[10, 10], 7), Some(vec![3, 4]));
        assert_eq!(fit_columns(&[10, 10], 5), None);
        assert_eq!(fit_columns(&[1, 1], 1), None);
    }

    /// Each level has its icon and color; a heading is indented two
    /// columns per level below the first, what follows it two more, and a
    /// wrapped heading lines up under its text. Quotes and lists keep
    /// their prefixes inside the section's indent; a heading inside them
    /// gets its icon but moves nothing.
    #[test]
    fn headings_indent_their_sections() {
        let source = "intro\n\n# A\n\na\n\n## B\n\n### C\n\n#### D\n\n##### E\n\n###### F\n\nf\n\n# G\n\n> q\n\n- i\n\n> ## H\n\ng";
        assert_eq!(
            md(source, 40),
            [
                "intro",
                "",
                "◉ A",
                "",
                "  a",
                "",
                "  ○ B",
                "",
                "    ● C",
                "",
                "      ✿ D",
                "",
                "        ◆ E",
                "",
                "          ◇ F",
                "",
                "            f",
                "",
                "◉ G",
                "",
                "  │ q",
                "",
                "  • i",
                "",
                "  │ ○ H",
                "",
                "  g"
            ]
        );
        let page = render("# a\n\n## b", Kind::Markdown, 40, true);
        let colors: Vec<Color> = (0..page.line_count())
            .filter_map(|l| {
                page.line(l)
                    .iter()
                    .map(|r| r.style.fg)
                    .find(|&c| c != Color::Default)
            })
            .collect();
        assert_eq!(colors, [Color::Yellow, Color::Green]);
        assert_eq!(
            md("## long heading text", 12),
            ["  ○ long", "    heading", "    text"]
        );
    }

    /// A section ends where the next heading of its level or higher
    /// starts, or at the end of the page; headings in quotes open none.
    #[test]
    fn sections_end_at_the_next_peer() {
        let page = render(
            "# A\n\n## B\n\nb\n\n### C\n\n## D\n\n> # Q\n\n# E\n\ne",
            Kind::Markdown,
            40,
            true,
        );
        let got: Vec<(usize, u8, usize)> = page
            .sections()
            .iter()
            .map(|s| (s.line, s.level, s.end))
            .collect();
        // Lines: A 0, B 2, b 4, C 6, D 8, Q 10, E 12, e 14.
        assert_eq!(
            got,
            [(0, 1, 12), (2, 2, 8), (6, 3, 8), (8, 2, 12), (12, 1, 15)]
        );
    }

    /// An embed is drawn and followed as the note link the index counts
    /// (decision 0080); an image stays `[image: alt]`. A heading's text is
    /// read as the index reads it: no link address, HTML kept, a line
    /// break one space.
    #[test]
    fn embeds_are_links_and_headings_read_as_indexed() {
        let page = render("see ![[e#H]] and ![x](y.png)", Kind::Markdown, 40, true);
        assert_eq!(page.link_count(), 1);
        assert_eq!(page.link_target(0), "e#H");
        assert_eq!(
            md("see ![[e#H]] and ![x](y.png)", 40),
            ["see e#H and [image: x]"]
        );
        let page = render(
            "# [x](rel) <b>y</b>

a
b
---",
            Kind::Markdown,
            40,
            true,
        );
        assert_eq!(page.heading_line("x <b>y</b>"), Some(0));
        assert!(page.heading_line("a b").is_some());
    }

    /// Frontmatter as properties (decision 0080): keys dimmed and padded,
    /// list values comma-separated, an unread line as written; nothing
    /// like it further down, where `---` stays a rule.
    /// Inline footnotes (MD6): `^[text]` as `¹(text)`, the text dimmed
    /// in place, numbered with the references; not in code, not escaped,
    /// not unclosed.
    #[test]
    fn inline_footnotes_are_dimmed_in_place() {
        let source = "A^[one **b**] B[^r] C^[two]. `^[c]` \\^[e] ^[open\n\n[^r]: R\n";
        assert_eq!(
            md(source, 60),
            ["A¹(one b) B² C³(two). ^[c] ^[e] ^[open", "", "² R"]
        );
        let page = render(source, Kind::Markdown, 60, true);
        let mut grid = Grid::new(60, 3);
        let area = grid.area();
        page.draw(&mut grid, area, 0);
        assert_eq!(grid.cell(1, 0).unwrap().style(), PLAIN, "the number");
        assert_eq!(grid.cell(2, 0).unwrap().style(), DIM, "(");
        assert_eq!(grid.cell(3, 0).unwrap().style(), DIM, "one");
        assert!(
            grid.cell(7, 0)
                .unwrap()
                .style()
                .mods
                .contains(Mods::DIM | Mods::BOLD)
        );
        // Only the reference is a link.
        assert_eq!(page.link_count(), 2);
    }

    /// Highlights (MD13): the marks left out, the text between on the
    /// highlight background, emphasis inside kept; an unmatched `==` and
    /// one in code as written.
    #[test]
    fn highlights_drop_their_marks() {
        let source = "a ==b *c*== d `==e==` ==f\n\n> [!tip] ==T==\n";
        assert_eq!(md(source, 60), ["a b c d ==e== ==f", "", "  ✦ T"]);
        let page = render(source, Kind::Markdown, 60, true);
        let mut grid = Grid::new(60, 3);
        let area = grid.area();
        page.draw(&mut grid, area, 0);
        let bg = |x, y| grid.cell(x, y).unwrap().style().bg;
        assert_eq!(
            (bg(1, 0), bg(2, 0), bg(4, 0)),
            (Color::Default, HIGHLIGHT_BG, HIGHLIGHT_BG)
        );
        assert!(grid.cell(4, 0).unwrap().style().mods.contains(Mods::ITALIC));
        assert_eq!((bg(5, 0), bg(8, 0)), (Color::Default, CODE_BG));
        assert_eq!(bg(4, 2), HIGHLIGHT_BG, "in a callout's title");
    }

    /// Comments (MD15): hidden inline and across lines and blocks, a
    /// heading or table cell in one too; one left open hides the rest;
    /// code keeps its `%%`; a highlight or inline footnote cut by one
    /// still ends.
    #[test]
    fn comments_are_hidden() {
        let source = "a %%b%% c `%%d%%`\n\n%%\n# Gone\n\n- [[gone]]\n%%\n\n\
                      | x | %%y%% |\n|---|---|\n\n==h %%i== j%% k ^[l %%m] n%% o\n\n\
                      ## Kept %%p%%\n\nq %%r\n\nnever";
        assert_eq!(
            md(source, 60),
            [
                "a  c %%d%%",
                "",
                "┌───┬──┐",
                "│ x │  │",
                "└───┴──┘",
                "",
                "h  k ¹(l  o",
                "",
                "  ○ Kept",
                "",
                "    q",
            ]
        );
        let page = render(source, Kind::Markdown, 60, true);
        assert_eq!(page.link_count(), 0);
        assert!(page.heading_line("Gone").is_none());
        assert!(page.heading_line("Kept %%p%%").is_some());
        let mut grid = Grid::new(60, 11);
        let area = grid.area();
        page.draw(&mut grid, area, 0);
        let style = |x| grid.cell(x, 6).unwrap().style();
        assert_eq!(style(0).bg, HIGHLIGHT_BG);
        assert_eq!(style(3), PLAIN, "the highlight ended");
        assert_eq!(style(10), PLAIN, "the footnote's dim ended");
        // An inline footnote from a secret's title into its body: none,
        // the title as if the body held no `]`, the text after it plain.
        let crossing = md("> [!secret] t ^[a\n> b] c\n\nafter", 60);
        assert_eq!(crossing, md("> [!secret] t ^[a\n> b c\n\nafter", 60));
        let page = render(
            "> [!secret] t ^[a\n> b] c\n\nafter",
            Kind::Markdown,
            60,
            true,
        );
        let mut grid = Grid::new(60, 4);
        let area = grid.area();
        page.draw(&mut grid, area, 0);
        assert_eq!(grid.cell(0, 3).unwrap().style(), PLAIN, "after");
        // A `%%` in a secret's body changes nothing shown.
        let with = md("> [!secret] t %%\n> a %% b\n\nafter %%\n\nend", 60);
        assert_eq!(with, md("> [!secret] t %%\n> a b\n\nafter %%\n\nend", 60));
        assert_eq!(with[1..], ["  •••••••• (click to show)", "", "end"]);
    }

    /// Math (MD19): TeX as written in the code style, its `_` and `*` no
    /// emphasis; a `$$` alone on its line adds no row; a lone `$` text.
    #[test]
    fn math_is_tex_in_the_code_style() {
        let source = "a $x_1 + *b*$ c $ d\n\n$$\n\\sum_i x_i\n$$\n\nend $$y$$ *e*";
        assert_eq!(
            md(source, 60),
            ["a x₁ + *b* c $ d", "", "∑ᵢ xᵢ", "", "end y e"]
        );
        let page = render(source, Kind::Markdown, 60, true);
        let mut grid = Grid::new(60, 5);
        let area = grid.area();
        page.draw(&mut grid, area, 0);
        assert_eq!(grid.cell(2, 0).unwrap().style(), CODE);
        assert_eq!(grid.cell(0, 2).unwrap().style(), CODE);
        assert_eq!(grid.cell(1, 0).unwrap().style(), PLAIN);
        assert!(grid.cell(6, 4).unwrap().style().mods.contains(Mods::ITALIC));
    }

    /// Bare links (MD17): drawn and clickable as links, a `www.` one
    /// opening as `https://`; trailing punctuation left out; none in code
    /// or another link, nor one `clickable` refuses.
    #[test]
    fn bare_links_are_links() {
        let source =
            "See www.a.org/x, https://b.org. `https://c.org` [d](https://e.org) https://f.org/ä";
        assert_eq!(
            md(source, 80),
            ["See www.a.org/x, https://b.org. https://c.org d https://f.org/ä"]
        );
        let page = render(source, Kind::Markdown, 80, true);
        let mut grid = Grid::new(80, 1);
        let area = grid.area();
        page.draw(&mut grid, area, 0);
        let target = |x| grid.link_target(grid.cell(x, 0).unwrap().link());
        assert_eq!(target(4), Some("https://www.a.org/x"));
        assert_eq!(target(17), Some("https://b.org"));
        assert_eq!(target(30), None, "the period");
        assert_eq!(target(33), None, "code");
        assert_eq!(target(46), Some("https://e.org"));
        assert_eq!(target(48), None, "ä");
        assert_eq!(grid.cell(4, 0).unwrap().style(), LINK);
    }

    /// Callouts (MD8, CB3): no bar, the type's icon and the title bold
    /// in its color, or its label; every row of the callout on its tint
    /// to the right edge, blank rows too, code keeping its own gray; a
    /// quote in a callout keeps its bar on the tint, a plain quote its
    /// bar alone.
    #[test]
    fn callouts_are_tinted_boxes_with_an_icon() {
        use crate::md::callout;
        let source = "> [!tip] Use *this*\n> body\n\n> [!WARNING]-\n> careful\n\n\
                      > [!my_type] \n\n> > [!quote] inner\n> > said\n\n> plain [!note]\n\n\
                      > [!info] a\n>\n> `c`\n> > q\n";
        assert_eq!(
            md(source, 40),
            [
                "  ✦ Use this",
                "  body",
                "",
                "  ⚠ Warning",
                "  careful",
                "",
                "  ✎ my_type",
                "",
                "│   ❝ inner",
                "│   said",
                "",
                "│ plain [!note]",
                "",
                "  ℹ a",
                "",
                "  c",
                "",
                "  │ q",
            ]
        );
        let page = render(source, Kind::Markdown, 40, true);
        let mut grid = Grid::new(40, 18);
        let area = grid.area();
        page.draw(&mut grid, area, 0);
        let style = |x, y| grid.cell(x, y).unwrap().style();
        let tip = callout::look("tip");
        let on_tip = |s: Style| s.bg(tip.tint());
        assert_eq!(style(0, 0), on_tip(PLAIN), "no bar");
        assert_eq!(
            (style(2, 0), style(4, 0)),
            (on_tip(tip.title()), on_tip(tip.title()))
        );
        assert!(style(8, 0).mods.contains(Mods::ITALIC | Mods::BOLD), "this");
        assert_eq!(
            (style(2, 1), style(39, 1)),
            (on_tip(PLAIN), on_tip(PLAIN)),
            "to the edge"
        );
        assert_eq!(style(0, 2), PLAIN, "the blank row after it");
        assert_eq!(
            style(2, 6),
            callout::look("note")
                .title()
                .bg(callout::look("note").tint())
        );
        let quote = callout::look("quote").tint();
        assert_eq!(
            (style(0, 8), style(2, 8)),
            (QUOTE_BAR, PLAIN.bg(quote)),
            "the outer quote"
        );
        assert_eq!(style(39, 8), PLAIN.bg(quote));
        assert_eq!(
            (style(0, 11), style(39, 11)),
            (QUOTE_BAR, PLAIN),
            "no callout"
        );
        let info = callout::look("info").tint();
        assert_eq!(
            (style(0, 14), style(39, 14)),
            (PLAIN.bg(info), PLAIN.bg(info)),
            "blank"
        );
        assert_eq!(style(2, 15).bg, CODE_BG, "code keeps its gray");
        assert_eq!(style(3, 15).bg, info);
        assert_eq!(style(2, 17), QUOTE_BAR.bg(info), "a quote in it");
        // `secret` hides its body (`secrets_are_one_fixed_line_until_shown`).
        for (name, label, _) in callout::TYPES.into_iter().filter(|t| t.0 != "secret") {
            let source = format!("> [!{name}]\n> x");
            let look = callout::look(name);
            assert_eq!(
                md(&source, 40),
                [format!("  {} {label}", look.icon), "  x".into()]
            );
            let page = render(&source, Kind::Markdown, 40, true);
            let mut grid = Grid::new(40, 2);
            let area = grid.area();
            page.draw(&mut grid, area, 0);
            assert_eq!(
                grid.cell(0, 0).unwrap().style(),
                PLAIN.bg(look.tint()),
                "{name}"
            );
            assert_eq!(
                grid.cell(4, 0).unwrap().style(),
                look.title().bg(look.tint()),
                "{name}"
            );
        }
        // The columns drawn stay the text's, so a fold's ` …` follows it.
        let page = render("> [!tip]- T\n> b", Kind::Markdown, 40, true);
        let mut grid = Grid::new(40, 1);
        let used = page.draw_line(&mut grid, (0, 0), 40, 0, None, &mut Vec::new());
        assert_eq!(used, 5);
    }

    /// A foldable callout is a section (MD9): from its title's row to
    /// its end, folded at first for `-`; it ends no heading's section.
    #[test]
    fn foldable_callouts_are_sections() {
        let source = "# A\n\n> [!tip]- T\n> b\n> c\n\ntext\n\n> [!note]+\n\n# B\n";
        let page = render(source, Kind::Markdown, 40, true);
        let got: Vec<_> = page
            .sections()
            .iter()
            .map(|s| (s.line, s.level, s.end, s.callout))
            .collect();
        assert_eq!(
            got,
            [
                (0, 1, 10, None),
                (2, 0, 5, Some(true)),
                (8, 0, 9, Some(false)),
                (10, 1, 11, None)
            ]
        );
    }

    /// A `[!secret]` callout (MD11): its title as any callout's, its body
    /// one fixed line, a link that shows it; no grapheme of the body on
    /// the screen, whatever it holds (links, a table, code, a nested
    /// callout). Shown by number, it is drawn whole.
    #[test]
    fn secrets_are_one_fixed_line_until_shown() {
        let body = "> zulu [[yankee]] https://xray.example\n> | whiskey | v |\n> |---|---|\n\
                    > | 1 | 2 |\n>\n> ```\n> victor\n> ```\n> > [!tip]- uniform\n> > tango\n";
        let source = format!("before\n\n> [!secret] PIN\n{body}\nafter\n\n> [!Secret]\n> sierra");
        let rows = md(&source, 40);
        assert_eq!(
            rows,
            [
                "before",
                "",
                "  ⚿ PIN",
                &format!("  {SECRET_LINE}"),
                "",
                "after",
                "",
                "  ⚿ Secret",
                &format!("  {SECRET_LINE}"),
            ]
        );
        let page = render(&source, Kind::Markdown, 40, true);
        // Only the two lines are links; nothing of the bodies is a
        // section, a heading or a block.
        let secrets: Vec<_> = (0..page.link_count())
            .map(|i| page.link_secret(i))
            .collect();
        assert_eq!(secrets, [Some(0), Some(1)]);
        assert_eq!((page.link_line(0), page.link_line(1)), (Some(3), Some(8)));
        assert!(page.sections().is_empty());
        let mut grid = Grid::new(40, 10);
        let area = grid.area();
        page.draw(&mut grid, area, 0);
        let screen: String = (0..10)
            .flat_map(|y| (0..40).map(move |x| (x, y)))
            .map(|(x, y)| grid.cell(x, y).unwrap().symbol().to_owned())
            .collect();
        for word in [
            "zulu", "yankee", "xray", "whiskey", "victor", "uniform", "tango", "sierra",
        ] {
            assert!(!screen.contains(word), "{word}");
        }
        let tint = crate::md::callout::look("secret").tint();
        assert_eq!(grid.cell(2, 3).unwrap().style(), DIM.bg(tint));
        // The first shown: drawn whole, the second still hidden.
        let rows = md_shown(&source, &[0]);
        assert!(rows.iter().any(|r| r.contains("zulu")), "{rows:?}");
        assert_eq!(rows.last().unwrap(), &format!("  {SECRET_LINE}"));
        // Whatever the parser makes of the first line, nothing past it is
        // drawn: a Setext underline making it a heading, inline code or a
        // link running on into the body.
        for source in [
            "> [!secret] t\n> -\n> https://zulu.example x",
            "> [!secret] `a\n> zulu`\n> b",
            "> [!secret] [a\n> zulu](https://zulu.example)\n> b",
        ] {
            let rows = md(source, 40);
            assert!(!rows.concat().contains("zulu"), "{source:?}: {rows:?}");
            assert_eq!(
                rows.last().unwrap(),
                &format!("  {SECRET_LINE}"),
                "{source:?}"
            );
            let page = render(source, Kind::Markdown, 40, true);
            assert_eq!(page.link_count(), 1, "{source:?}: only the secret's line");
        }
        // Without a body, no line: there is nothing to hide.
        assert_eq!(md("> [!secret] only a title", 40), ["  ⚿ only a title"]);
    }

    /// Footnotes (MD5): a reference is its number in superscript, by
    /// first reference; a definition is drawn where written, its number
    /// hanging; each number is a link to the other. An undefined
    /// reference stays as written; a definition no reference names has
    /// a dimmed number that leads nowhere.
    #[test]
    fn footnotes_are_numbered_and_linked() {
        let source = "Text[^b] and[^a] again[^B] or [^x].\n\n[^a]: First\n    line.\n\n\
                      [^b]: Second.\n\n[^z]: Unused.\n";
        assert_eq!(
            md(source, 40),
            [
                "Text¹ and² again¹ or [^x].",
                "",
                "² First",
                "  line.",
                "",
                "¹ Second.",
                "",
                "³ Unused.",
            ]
        );
        let page = render(source, Kind::Markdown, 40, true);
        // The references, then the definitions' numbers; not the unused.
        let jumps: Vec<_> = (0..page.link_count())
            .map(|i| (page.link_line(i), page.footnote_jump(i)))
            .collect();
        assert_eq!(
            jumps,
            [
                (Some(0), Some(Some(5))),
                (Some(0), Some(Some(2))),
                (Some(0), Some(Some(5))),
                (Some(2), Some(Some(0))),
                (Some(5), Some(Some(0))),
            ]
        );
        let mut grid = Grid::new(40, 8);
        let area = grid.area();
        page.draw(&mut grid, area, 0);
        assert_eq!(grid.cell(4, 0).unwrap().style(), LINK);
        assert_eq!(grid.cell(0, 2).unwrap().style(), LINK);
        assert_eq!(grid.cell(0, 7).unwrap().style(), DIM);
    }

    #[test]
    fn frontmatter_is_drawn_as_properties() {
        let source = "---\ntitle: Plan\ntags: [a, b]\nnested:\n  k: 1\n---\n# Top\n";
        assert_eq!(
            md(source, 40),
            [
                "title   Plan",
                "tags    a, b",
                "nested",
                "  k: 1",
                "",
                "◉ Top"
            ]
        );
        let page = render(source, Kind::Markdown, 40, true);
        let mut grid = Grid::new(40, 6);
        let area = grid.area();
        page.draw(&mut grid, area, 0);
        assert_eq!(grid.cell(0, 0).unwrap().style(), DIM);
        assert_eq!(grid.cell(8, 0).unwrap().style(), PLAIN);
        assert_eq!(grid.cell(2, 3).unwrap().style(), DIM);
        assert_eq!(page.number(0), Some(2));
        assert_eq!(page.number(3), Some(5));
        assert_eq!(page.heading_line("top"), Some(5));
        assert_eq!(md("---\n---\ntext", 40), ["text"]);
        // A `[[link]]` value is drawn and followed as a link.
        let source = "---\nup: \"[[plan#Goals|P]]\"\nrel: [\"[[x]]\", y]\n---\n";
        assert_eq!(md(source, 40), ["up   P", "rel  x, y"]);
        let page = render(source, Kind::Markdown, 40, true);
        assert_eq!(page.link_count(), 2);
        assert_eq!(
            (page.link_target(0), page.link_line(0)),
            ("plan#Goals", Some(0))
        );
        assert_eq!((page.link_target(1), page.link_line(1)), ("x", Some(1)));
        let rows = md("text\n\n---\ntitle: x\n---", 40);
        assert!(
            rows[2].starts_with('─') && rows[4] == "  ○ title: x",
            "{rows:?}"
        );
    }

    #[test]
    fn links_headings_and_blocks_are_located() {
        let source = "# Top\n\nfirst [[a]] then\n[[b#Part|shown]]\n\n## Part\n\nA block. ^blk-1\n\n- item ^x";
        let page = render(source, Kind::Markdown, 12, true);
        assert_eq!(page.link_count(), 2);
        assert_eq!(page.link_target(0), "a");
        assert_eq!(page.link_target(1), "b#Part");
        let lines = md(source, 12);
        let line_of = |text: &str| lines.iter().position(|l| l.contains(text));
        assert!(
            lines[page.link_line(0).unwrap()].contains("first a"),
            "{lines:?}"
        );
        assert!(
            lines[page.link_line(1).unwrap()].contains("shown"),
            "{lines:?}"
        );
        assert_eq!(page.heading_line("part"), line_of("○ Part"));
        assert_eq!(page.heading_line("TOP"), Some(0));
        assert_eq!(page.heading_line("nope"), None);
        assert_eq!(page.block_line("blk-1"), line_of("A block."));
        assert_eq!(page.block_line("x"), line_of("• item"));
        assert!(
            !lines.iter().any(|l| l.contains('^')),
            "block ids are hidden: {lines:?}"
        );
        // The selected link is drawn reversed; the other is not.
        let mut grid = Grid::new(12, u16::try_from(page.line_count()).unwrap());
        let row = u16::try_from(page.link_line(1).unwrap()).unwrap();
        let mut clickable = Vec::new();
        page.draw_line(
            &mut grid,
            (0, row),
            12,
            usize::from(row),
            Some(1),
            &mut clickable,
        );
        // Both links are clickable where they are drawn.
        assert!(
            clickable
                .iter()
                .any(|c| c.target == LinkTarget::Note(1) && c.y == row)
        );
        let reversed: Vec<bool> = (0..12)
            .map(|x| {
                grid.cell(x, row)
                    .unwrap()
                    .style()
                    .mods
                    .contains(Mods::REVERSED)
            })
            .collect();
        assert!(reversed.iter().any(|&r| r), "{reversed:?}");
        let first = u16::try_from(page.link_line(0).unwrap()).unwrap();
        assert!((0..12).all(|x| {
            !grid
                .cell(x, first)
                .unwrap()
                .style()
                .mods
                .contains(Mods::REVERSED)
        }));
    }

    #[test]
    fn block_ids() {
        assert_eq!(block_id("text ^abc"), Some((4, "abc")));
        assert_eq!(block_id("text  ^a-1  "), Some((4, "a-1")));
        assert_eq!(block_id("text^abc"), None);
        assert_eq!(block_id("text ^"), None);
        assert_eq!(block_id("text ^a b"), None);
    }

    #[test]
    fn plain_text_is_shown_as_written() {
        assert_eq!(
            rows("# not a heading\n- not a list\n\n**x**", Kind::Plain, 40),
            ["# not a heading", "- not a list", "", "**x**"]
        );
        assert_eq!(rows("tab\there", Kind::Plain, 40), ["tab    here"]);
    }

    // Escape injection: ESC, CSI, OSC 52 and BiDi in every context are
    // spelled out, and never reach a cell; entities that decode to a
    // control character are caught too.
    #[test]
    fn hostile_text_is_inert_everywhere() {
        let hostile = "a\u{1b}[2J\u{9b}31m\u{1b}]52;c;aGk=\u{7}\u{202E}z";
        let sources = [
            hostile.to_owned(),
            format!("# {hostile}"),
            format!("`{hostile}`"),
            format!("```\n{hostile}\n```"),
            format!("[{hostile}](http://{hostile})"),
            format!("[[{hostile}]]"),
            format!("- {hostile}"),
            format!("> {hostile}"),
            format!("| {hostile} |\n|---|"),
            "&#27;[2J &#x9b; &#8238;".to_owned(),
        ];
        for source in &sources {
            for kind in [Kind::Markdown, Kind::Plain] {
                let shown = rows(source, kind, 30).join("\n");
                assert!(
                    !shown.contains(|c| c != '\n' && is_forbidden(c)),
                    "{source:?}: {shown:?}"
                );
            }
        }
        assert!(md(hostile, 80)[0].contains("<U+001B>[2J"));
        assert!(md("&#27;x", 80)[0].contains("<U+001B>x"));
    }

    /// A clickable link's cells, on every row it wraps to and through
    /// its emphasis, carry its target and show no address; other text
    /// and a refused target carry none, and the refused one keeps its
    /// address.
    #[test]
    fn clickable_links_mark_their_cells() {
        let source = "go [to **the** site](https://e.org/x) now [f](file:///x)";
        let page = render(source, Kind::Markdown, 12, true);
        let height = u16::try_from(page.line_count()).unwrap();
        let mut grid = Grid::new(12, height);
        let area = grid.area();
        page.draw(&mut grid, area, 0);
        let shown: Vec<String> = (0..height)
            .map(|y| {
                (0..12)
                    .map(|x| grid.cell(x, y).unwrap().symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect();
        assert_eq!(shown, ["go to the", "site now f", "(file:///x)"]);
        let target = |x, y| grid.link_target(grid.cell(x, y).unwrap().link());
        // "to the" on row 0 and "site" on row 1, the bold "the" too.
        for (x, y) in [(3, 0), (4, 0), (6, 0), (8, 0), (0, 1), (3, 1)] {
            assert_eq!(target(x, y), Some("https://e.org/x"), "({x}, {y})");
        }
        for (x, y) in [(0, 0), (2, 0), (5, 1), (9, 1), (0, 2)] {
            assert_eq!(target(x, y), None, "({x}, {y})");
        }
        // An entity that decodes to ESC makes the target refused.
        assert_eq!(
            md("[x](https://e.org/&#27;)", 40),
            ["x (https://e.org/<U+001B>)"]
        );
    }

    /// Phase 3 acceptance: every file in tests/corpus/escape renders as
    /// inert text, in every context, and as its golden output.
    #[test]
    fn escape_corpus() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/escape");
        #[expect(
            clippy::disallowed_methods,
            reason = "test switch to rewrite golden files"
        )]
        let update = std::env::var_os("UPDATE_GOLDEN").is_some();
        let mut checked = 0;
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            if !name.ends_with(".md") || name == "README.md" {
                continue;
            }
            let source = String::from_utf8(std::fs::read(&path).unwrap()).unwrap();
            for kind in [Kind::Markdown, Kind::Plain] {
                let shown = rows(&source, kind, 60).join("\n");
                assert!(
                    !shown.contains(|c| c != '\n' && is_forbidden(c)),
                    "{name} {kind:?}: {shown:?}"
                );
            }
            // Every clickable link holds a target `clickable` accepts.
            let page = render(&source, Kind::Markdown, 60, true);
            let height = u16::try_from(page.line_count()).unwrap();
            let mut grid = Grid::new(60, height);
            let area = grid.area();
            page.draw(&mut grid, area, 0);
            for (x, y) in (0..height).flat_map(|y| (0..60).map(move |x| (x, y))) {
                let link = grid.cell(x, y).unwrap().link();
                if let Some(target) = grid.link_target(link) {
                    assert!(clickable(target), "{name}: {target:?}");
                }
            }
            let shown = rows(&source, Kind::Markdown, 60).join("\n") + "\n";
            let golden = path.with_extension("golden");
            if update {
                std::fs::write(&golden, &shown).unwrap();
            }
            let want = std::fs::read_to_string(&golden)
                .unwrap_or_else(|_| panic!("{name}: no golden file; run with UPDATE_GOLDEN=1"));
            assert_eq!(shown, want, "{name} differs from its golden file");
            checked += 1;
        }
        assert!(checked >= 11, "only {checked} corpus files");
    }

    // Deep nesting neither overflows the stack nor indents without end.
    #[test]
    fn deep_nesting_is_bounded() {
        let started = std::time::Instant::now();
        let quotes = format!("{}deep", ">".repeat(10_000));
        let page = render(&quotes, Kind::Markdown, 40, true);
        assert!(page.line_count() >= 1);
        let lists: String = (0..2_000)
            .map(|i| format!("{}- x\n", "  ".repeat(i)))
            .collect();
        let page = render(&lists, Kind::Markdown, 40, true);
        assert!(page.line_count() >= 1);
        assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
        let shown = md(&quotes, 40);
        assert!(shown.iter().all(|l| l.chars().count() <= 40));
    }

    // Hostile shapes for the Markdown extensions (MD22) take time linear
    // in their size, in the viewer and live mode: before the review each
    // took minutes (a bare link's scans, open highlight marks, comment
    // delimiters against secrets, a callout's line per nested quote, the
    // frontmatter's first line per event).
    #[test]
    fn hostile_shapes_take_linear_time() {
        let n = 20_000;
        let started = std::time::Instant::now();
        for text in [
            "_www.a".repeat(n),
            format!("{}ä", "(www.a.a".repeat(n)),
            format!("www.a.org/{}", ")".repeat(n)),
            "==a *b* ".repeat(n),
            format!(
                "{} {}",
                "==a== ".repeat(n / 2),
                "https://a.org ".repeat(n / 2)
            ),
            format!(
                "{}{}",
                "> [!secret]\n> x\n\n".repeat(n / 8),
                "%% ".repeat(n)
            ),
            format!("{}[!note] t", "> ".repeat(n)),
            // LK9: a frontmatter list of many items, many note links.
            format!("---\naliases:\n{}---\n", "  - a\n".repeat(n)),
            "[p](plan.md) [q](../a/b%20c.md#H) ".repeat(n / 2),
        ] {
            let page = render(&text, Kind::Markdown, 80, true);
            assert!(page.line_count() >= 1);
            let _ = crate::editor::live::parse(&text, true);
        }
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    }

    // A large note renders in reasonable time and memory: one megabyte of
    // short lines, as Markdown and as plain text.
    #[test]
    fn large_notes() {
        let big = "word ".repeat(200_000);
        let started = std::time::Instant::now();
        for kind in [Kind::Markdown, Kind::Plain] {
            let page = render(&big, kind, 80, true);
            assert!(page.line_count() > 10_000);
        }
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    }

    /// Every line's width, trailing spaces left out (they hang, and the
    /// grid clips them), is at most the page's.
    fn assert_fits(page: &Page, width: u16) -> Result<(), String> {
        for line in 0..page.line_count() {
            // Measured as drawn: each run on its own, as `draw_selected`
            // hands it to the grid. Joining runs first would measure
            // graphemes that span two runs (`*` and U+FE0F, which the
            // parser splits) as one, which is not what is drawn.
            let runs: Vec<&str> = page
                .line(line)
                .iter()
                .filter(|r| !matches!(r.text, Text::Rule))
                .map(|r| page.text_of(&r.text))
                .collect();
            // Trailing spaces hang (the grid clips them), and may span
            // several runs: leave them all out.
            let mut runs = runs;
            while let Some(last) = runs.last_mut() {
                *last = last.trim_end_matches(' ');
                if last.is_empty() {
                    runs.pop();
                } else {
                    break;
                }
            }
            let shown: usize = runs.iter().map(|r| display_width(r)).sum();
            // A wide character with only one column left (a one-column
            // page, or beside an indent) gets a line of its own and the
            // grid draws a space: only that last grapheme may overflow.
            let last = runs
                .last()
                .and_then(|r| {
                    unicode_segmentation::UnicodeSegmentation::graphemes(
                        r.trim_end_matches(' '),
                        true,
                    )
                    .next_back()
                })
                .map_or(0, display_width);
            let wide_last = last == 2 && shown - last < usize::from(width);
            if shown > usize::from(width) && !wide_last {
                return Err(format!("line {line} is {shown} wide, page {width}"));
            }
        }
        Ok(())
    }

    #[test]
    fn no_line_is_wider_than_the_page() {
        let source = "# Heading that is long\n\n- item with words\n  1. nested numbered item\n\n> quote with a long line of text\n\n`code` and [link](http://example.org/a/long/path)\n\n> - [ ] quoted task in a list";
        for width in [1, 2, 3, 5, 13, 40] {
            for kind in [Kind::Markdown, Kind::Plain] {
                assert_fits(&render(source, kind, width, true), width).unwrap();
            }
        }
    }

    /// Each row's note line, `0` for none.
    fn numbers(source: &str, kind: Kind, width: u16) -> Vec<u32> {
        let page = render(source, kind, width, true);
        (0..page.line_count())
            .map(|i| page.number(i).unwrap_or(0))
            .collect()
    }

    /// A row has the number of the note line that starts on it, counted
    /// as the editor does; wrapped rows, blanks, the renderer's blank row
    /// between blocks and table borders have none.
    #[test]
    fn rows_carry_the_note_lines_they_start() {
        let source = "# Title\n\none two three\nfour\n\n- a\n- [ ] b\n\n> q\n> r\n\n---";
        assert_eq!(
            md(source, 12),
            [
                "◉ Title",
                "",
                "  one two",
                "  three",
                "  four",
                "",
                "  • a",
                "  • [ ] b",
                "",
                "  │ q",
                "  │ r",
                "",
                "  ──────────"
            ]
        );
        assert_eq!(
            numbers(source, Kind::Markdown, 12),
            [1, 0, 2, 0, 3, 0, 4, 5, 0, 6, 7, 0, 8]
        );
        // `\r\n` is one line break, as in the editor.
        assert_eq!(numbers("a\r\nb", Kind::Markdown, 9), [1, 2]);
        // Code keeps its lines; a blank one, or one of spaces only, has
        // no number and is not counted, nor have its fences, which make
        // no row: no gap.
        let code = "a\n\n```rust\nx\n\ny\n```\n\nb";
        assert_eq!(numbers(code, Kind::Markdown, 9), [1, 0, 2, 0, 3, 0, 4]);
        assert_eq!(numbers("```\nx\n   \ny\n```", Kind::Markdown, 9), [1, 0, 2]);
        assert_eq!(numbers("> ~~~\n> x\n> ~~~", Kind::Markdown, 9), [1]);
        // A fence on a list item's line: its first code line is drawn on
        // the item's row, numbered next.
        let item = "a\n\n- ```rust\n  x\n  ```\n- b";
        assert_eq!(md(item, 20), ["a", "", "•  x", "• b"]);
        assert_eq!(numbers(item, Kind::Markdown, 20), [1, 0, 2, 3]);
        // A boxed table: rows numbered, borders not; the `|-|` line
        // under the header makes no row and is not counted: no gap.
        assert_eq!(
            numbers("| a |\n|---|\n| b |\n| c |", Kind::Markdown, 20),
            [0, 1, 0, 2, 0, 3, 0]
        );
        let unboxed = "| a | b | c |\n|-|-|-|\n| d | e | f |";
        assert_eq!(numbers(unboxed, Kind::Markdown, 8), [1, 0, 0, 2, 0]);
        // Plain text: every line its own, blanks without.
        assert_eq!(numbers("aaa bbb\n\nc", Kind::Plain, 4), [1, 0, 0, 2]);
        // Each row's line, wrapped ones included, for copying.
        let page = render("# T\n\naaa bbb\n\n| x |\n|-|", Kind::Markdown, 8, true);
        let lines: Vec<_> = (0..page.line_count()).map(|i| page.note_line(i)).collect();
        assert_eq!(
            lines,
            [Some(1), None, Some(2), Some(2), None, None, Some(3), None]
        );
        // A reference link's address is numbered by the link, not by its
        // definition further down (`ftp:` is not clickable, so its
        // address is shown).
        assert_eq!(
            numbers("[x][r] and words\n\n[r]: ftp://e.org", Kind::Markdown, 9),
            [1, 0, 0, 0]
        );
    }

    proptest::proptest! {
        // Numbers only go up, and never past the note's last line.
        #[test]
        fn numbers_increase_within_the_note(
            parts in proptest::collection::vec(
                proptest::sample::select(vec![
                    "# ", "- ", "1. ", "> ", "```\n", "|", "|-|", "---", "\n", "\r\n", "\n\n",
                    "word ", "[x][r]", "[r]: http://e.org\n", "- [ ] ", "<b>", "\t", "\u{1b}",
                ]),
                0..40,
            ),
            width in 1u16..30,
        ) {
            let source: String = parts.concat();
            let lines = u32::try_from(source.matches('\n').count()).unwrap() + 1;
            for kind in [Kind::Markdown, Kind::Plain] {
                let mut last = 0;
                for n in numbers(&source, kind, width).into_iter().filter(|&n| n > 0) {
                    proptest::prop_assert!(n > last && n <= lines, "{n} after {last} of {lines}");
                    last = n;
                }
            }
        }

        // Anything at all: no panic, no line wider than the page, nothing
        // forbidden on screen.
        #[test]
        fn any_text_renders_safely(source in proptest::prelude::any::<String>(), width in 1u16..40) {
            for kind in [Kind::Markdown, Kind::Plain] {
                let page = render(&source, kind, width, true);
                assert_fits(&page, width).map_err(proptest::test_runner::TestCaseError::fail)?;
                let height = u16::try_from(page.line_count().min(200)).unwrap();
                let mut grid = Grid::new(width, height);
                let area = grid.area();
                page.draw(&mut grid, area, 0);
                for y in 0..height {
                    for x in 0..width {
                        let symbol = grid.cell(x, y).unwrap().symbol();
                        proptest::prop_assert!(!symbol.contains(is_forbidden));
                    }
                }
            }
        }

        // Markdown-shaped text, to reach the parser's constructs.
        #[test]
        fn markdown_shapes_render_safely(
            parts in proptest::collection::vec(
                proptest::sample::select(vec![
                    "# ", "## ", "- ", "1. ", "> ", "```\n", "`", "*", "**", "~~", "[", "]", "(",
                    ")", "[[", "]]", "|", "---", "\n", "\n\n", "  ", "word", "日本", "&#27;",
                    "<b>", "\u{1b}[2J", "\u{202E}", "\t", "- [ ] ", "![", "<https://x>",
                ]),
                0..60,
            ),
            width in 1u16..30,
        ) {
            let source: String = parts.concat();
            let page = render(&source, Kind::Markdown, width, true);
            assert_fits(&page, width).map_err(proptest::test_runner::TestCaseError::fail)?;
        }
    }
}
