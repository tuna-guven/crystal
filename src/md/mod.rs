//! Markdown and plain text for the screen: untrusted note text in, text
//! safe to draw out. Read `safe` first: the sanitizer, whose `SafeText` is
//! all the renderer draws besides fixed text.
//!
//! Parts: the sanitizer (`safe`), the renderer over pulldown-cmark events
//! (`render`), the check of which link targets may be clickable (`link`),
//! the blocks a link can point into (`blocks`), a note's properties
//! (`props`), its footnotes' numbers (`footnotes`), its highlights
//! (`highlight`) and comments (`comment`), its bare links (`bare`),
//! math's Unicode (`tex`), its Markdown links to notes (`notelink`).
//! Every reader of a note parses it through `events`.

// Code that reads untrusted text must not panic (decision 0088): every
// index is checked (`get`) or carries an `expect` saying why it is in
// bounds.
#![cfg_attr(
    not(test),
    deny(
        clippy::indexing_slicing,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::cast_possible_truncation
    )
)]

use std::ops::Range;

use pulldown_cmark::{CowStr, Event, MetadataBlockKind, Options, Parser, Tag, TagEnd};
use zeroize::Zeroizing;

/// The one set of parser options for Markdown notes: the renderer, live
/// mode, the note index and the block finder all read notes the same way,
/// so a link, tag or heading Crystal draws is one it indexes, and the
/// reverse (decision 0080).
pub const OPTIONS: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_FOOTNOTES)
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS)
    .union(Options::ENABLE_WIKILINKS)
    .union(Options::ENABLE_MATH);

pub mod bare;
pub mod blocks;
pub mod callout;
pub mod comment;
pub mod footnotes;
pub mod highlight;
pub mod link;
pub mod notelink;
pub mod props;
pub mod render;
pub mod safe;
pub mod tex;

/// A note's frontmatter, Obsidian's properties: a `---` line first in the
/// note, up to the next `---` line (trailing blanks allowed on both).
/// `all` runs from the note's start to past the closing line's break,
/// `inner` is the text between the two lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frontmatter {
    pub all: Range<usize>,
    pub inner: Range<usize>,
}

/// The note's frontmatter, if it starts with one. Only at the very top,
/// as in Obsidian: pulldown-cmark's own option takes a `---` block
/// anywhere, which would turn a rule, text and a rule into properties.
pub fn frontmatter(text: &str) -> Option<Frontmatter> {
    // One line ending (`\n` or `\r\n`, as the sanitizer keeps them), then
    // blanks: a lone `\r` is spelled out on screen, so it is no fence.
    let fence = |line: &str| {
        let line = line.strip_suffix('\n').unwrap_or(line);
        let line = line.strip_suffix('\r').unwrap_or(line);
        line.trim_end_matches([' ', '\t']) == "---"
    };
    let mut lines = text.split_inclusive('\n');
    let first = lines.next()?;
    if !fence(first) || !first.ends_with('\n') {
        return None;
    }
    let mut at = first.len();
    for line in lines {
        if fence(line) {
            return Some(Frontmatter {
                all: 0..at + line.len(),
                inner: first.len()..at,
            });
        }
        at += line.len();
    }
    None
}

/// The parser's events for a Markdown note, each with its range in
/// `text`: a frontmatter first as a metadata block (one text event for
/// its inner lines, none if empty), then the rest of the note parsed on
/// its own, as Obsidian reads it, with `OPTIONS`.
pub fn events(text: &str) -> impl Iterator<Item = (Event<'_>, Range<usize>)> {
    let found = frontmatter(text);
    let skip = found.as_ref().map_or(0, |f| f.all.end);
    let head = found.into_iter().flat_map(move |f| {
        let kind = MetadataBlockKind::YamlStyle;
        let inner = (!f.inner.is_empty()).then(|| {
            let t = Event::Text(CowStr::Borrowed(&text[f.inner.clone()]));
            (t, f.inner.clone())
        });
        [(Event::Start(Tag::MetadataBlock(kind)), f.all.clone())]
            .into_iter()
            .chain(inner)
            .chain([(Event::End(TagEnd::MetadataBlock(kind)), f.all)])
    });
    let rest = Parser::new_ext(&text[skip..], OPTIONS)
        .into_offset_iter()
        .map(move |(event, r)| (event, r.start + skip..r.end + skip));
    head.chain(rest)
}

/// What an event inside a heading adds to the heading's text, one rule
/// for the index, the viewer and live mode's jumps, so a `[[#heading]]`
/// the index suggests is one the viewer finds (decision 0080): text,
/// inline code, math's TeX (MD19) and HTML as parsed, a line break as one
/// space. What else
/// the viewer draws (a link's address, a task box) is no part of it.
pub fn heading_text<'e>(event: &'e Event<'_>) -> Option<&'e str> {
    match event {
        Event::Text(t)
        | Event::Code(t)
        | Event::InlineMath(t)
        | Event::DisplayMath(t)
        | Event::InlineHtml(t) => Some(t),
        Event::SoftBreak | Event::HardBreak => Some(" "),
        _ => None,
    }
}

/// Whether the `$$` at `at` in `text` stands alone on its line, but for
/// blanks and quote markers (MD19): a fence of display math, whose line
/// the viewer gives no row and live mode hides until edited. Only the
/// blanks and markers next to it are read, never the rest of its line:
/// a line of many `$$` read whole for each took time growing with the
/// square of the line (review AV6).
pub fn math_fence(text: &str, at: usize) -> bool {
    let (Some(before), Some(after)) = (text.get(..at), text.get(at..)) else {
        return false;
    };
    let Some(after) = after.strip_prefix("$$") else {
        return false;
    };
    let lead = before
        .bytes()
        .rev()
        .take_while(|&b| b != b'\n')
        .all(|b| matches!(b, b'>' | b' ' | b'\t'));
    let trail = after
        .bytes()
        .take_while(|&b| b != b'\n')
        .all(|b| matches!(b, b'\r' | b' ' | b'\t'));
    lead && trail
}

/// The box of the task a press at `at` lands on (MD21): the byte between
/// the brackets of a `[ ]`, `[x]` or `[X]` the parser reads as a task, not
/// one wholly in a comment (drawn as text there).
pub fn task_box(text: &str, at: usize) -> Option<usize> {
    // A press off anything like a box parses nothing.
    let boxed = |s: usize| {
        matches!(
            text.as_bytes().get(s..s + 3),
            Some([b'[', b' ' | b'x' | b'X', b']'])
        )
    };
    if !(at.saturating_sub(2)..=at).any(boxed) {
        return None;
    }
    let found = events(text).find_map(|(event, range)| match event {
        Event::TaskListMarker(_) if range.contains(&at) => Some(range),
        _ => None,
    })?;
    let written = matches!(
        text.as_bytes().get(found.clone()),
        Some([b'[', b' ' | b'x' | b'X', b']'])
    );
    let commented = comment::hidden(&comment::comments(text), text, &found);
    (written && !commented).then_some(found.start + 1)
}

/// Appends `text` to `buffer`; if it would not fit, moves to a larger
/// buffer first so the old one is wiped, never reallocated in place.
pub fn push_wiped(buffer: &mut Zeroizing<String>, text: &str) {
    let needed = buffer.len() + text.len();
    if needed > buffer.capacity() {
        let mut larger = Zeroizing::new(String::with_capacity(needed.max(buffer.capacity() * 2)));
        larger.push_str(buffer);
        *buffer = larger;
    }
    buffer.push_str(text);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fence of display math is a `$$` alone on its line but for blanks
    /// and quote markers; a line of many `$$` is read in linear time, not
    /// once whole for each (review AV6: 256 KiB of `$` took 1.8 s).
    #[test]
    fn math_fences_alone_on_their_line() {
        for (text, at, fence) in [
            ("$$", 0, true),
            ("> $$ \r\n", 2, true),
            (" \t>$$\t\nx", 3, true),
            ("x\n$$\ny", 2, true),
            ("a $$", 2, false),
            ("$$ a", 0, false),
            ("$$$$", 0, false),
            ("$$$$", 2, false),
            ("$", 0, false),
            ("é$$", 2, false),
        ] {
            assert_eq!(math_fence(text, at), fence, "{text:?} at {at}");
        }
        let line = "$$".repeat(128 << 10);
        let started = std::time::Instant::now();
        assert!(!(0..line.len()).any(|at| math_fence(&line, at)));
        let took = started.elapsed();
        assert!(took < std::time::Duration::from_secs(1), "{took:?}");
    }

    /// A task's box (MD21): only three bytes the parser reads as a task,
    /// not in code or a comment, not a `[ ]` outside a list item.
    #[test]
    fn task_boxes() {
        let text = "- [ ] a\n- [x] b\n  * [X] c\n\n[ ] d\n\n`- [ ]`\n\n%%\n- [ ] e\n%%\n";
        let at = |s: &str| text.find(s).unwrap();
        for i in 2..5 {
            assert_eq!(task_box(text, i), Some(3), "{i}");
        }
        assert_eq!(task_box(text, at("[x]") + 1), Some(at("[x]") + 1));
        assert_eq!(task_box(text, at("[X]")), Some(at("[X]") + 1));
        for i in [0, 1, 5, at("[ ] d") + 1, at("`- [ ]`") + 4, at("[ ] e") + 1] {
            assert_eq!(task_box(text, i), None, "{i}");
        }
    }

    /// Frontmatter only on the note's first line, as in Obsidian, closed
    /// by a `---` line; never further down, where `---` is a rule.
    #[test]
    fn frontmatter_only_at_the_top() {
        let f = frontmatter("---\na: b\n---\ntext").unwrap();
        assert_eq!((f.all, f.inner), (0..13, 4..9));
        let f = frontmatter("--- \r\n---\r\n").unwrap();
        assert_eq!((f.all, f.inner), (0..11, 6..6));
        assert_eq!(frontmatter("---\na: b\n--- \n").unwrap().all, 0..14);
        for text in [
            "---\na: b",
            "---",
            "x\n---\na\n---\n",
            " ---\na\n---",
            "----\na\n---",
            "---\na\n...\n",
            "---\r\r\na\n---\n",
        ] {
            assert_eq!(frontmatter(text), None, "{text:?}");
        }
        // A `---` block further down is a rule and a Setext heading.
        let names: Vec<String> = events("para\n\n---\na: b\n---\n")
            .map(|(e, _)| format!("{e:?}"))
            .collect();
        assert!(!names.iter().any(|e| e.contains("Metadata")), "{names:?}");
    }

    /// After the frontmatter the note is parsed on its own, and every
    /// range is into the whole note: a fence or link definition inside
    /// the frontmatter reaches nothing after it.
    #[test]
    fn the_rest_is_parsed_on_its_own() {
        let text = "---\nx: ```\n[r]: http://a\n---\n# Head [r]\n";
        let got: Vec<(String, &str)> = events(text)
            .map(|(e, r)| (format!("{e:?}"), &text[r]))
            .collect();
        assert!(got[0].0.starts_with("Start(MetadataBlock"));
        assert_eq!(got[1].1, "x: ```\n[r]: http://a\n");
        assert!(got[3].0.starts_with("Start(Heading"), "{got:?}");
        assert_eq!(got[4].1, "Head ");
        assert!(!got.iter().any(|(e, _)| e.contains("Link")), "{got:?}");
    }
}
