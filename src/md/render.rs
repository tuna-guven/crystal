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

use pulldown_cmark::{Alignment, HeadingLevel};

use super::bare::Bare;
use super::footnotes::Numbers;
use super::highlight::Mark;
use super::safe::{SafeText, sanitize};
use crate::notes::model::lines;
use crate::ui::grid::{Color, Mods, Style};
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
    let extension = bytes.len().checked_sub(4).and_then(|at| bytes.get(at..));
    if bytes.len() > 4 && extension.is_some_and(|e| e.eq_ignore_ascii_case(b".txt")) {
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

crate::notes::model::assert_not_impl!(Page: std::fmt::Debug, std::fmt::Display, Clone);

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
#[expect(clippy::indexing_slicing, reason = "i < sections.len() by the loop")]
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
#[expect(
    clippy::indexing_slicing,
    reason = "first is resized to hold n just before"
)]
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

mod blocks;
mod builder;
mod inline;
mod layout;
mod page;
mod table;

pub use table::fit_columns;

#[cfg(test)]
mod tests;
