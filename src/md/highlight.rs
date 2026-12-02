//! Highlight, `==text==` (Obsidian, decision 0080; pulldown-cmark has
//! none): where its marks are, one rule for the viewer and live mode.
//!
//! A mark is a run of exactly two `=` written as is in a text event (not
//! escaped, not an entity, never in code, frontmatter, an autolink or a
//! `[[link]]`'s target). One not followed by a blank opens, one not
//! preceded by a blank closes the nearest open one, in the same element
//! (`==a *b* c==` across emphasis, not `*a ==b* c==`; an inline footnote
//! is an element too) and on the same
//! line: a pair never crosses a line, so none reaches from a callout's
//! title into a `[!secret]`'s body. An unmatched `==` stays as written.

use std::ops::Range;

use pulldown_cmark::{Event, LinkType, Tag};

use super::bare::links;
use super::events;
use super::footnotes::{Inline, Numbers};

/// A `==` mark: where it is written, whether it opens a highlight, and
/// where its highlight ends (past its closing mark).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub at: usize,
    pub open: bool,
    pub end: usize,
}

/// The highlight marks in `text`, a Markdown note, in order.
pub fn marks(text: &str) -> Vec<Mark> {
    // Most notes have none: no parse for them.
    if !text.contains("==") {
        return Vec::new();
    }
    let mut found = Vec::new();
    // Open marks waiting for their close, each with its element depth;
    // the depths never fall from the first to the last, so an element's
    // end drops its own from the end (MD22: no rescan, no quadratic
    // time on a long line).
    let mut open: Vec<(usize, usize)> = Vec::new();
    // The inline elements open, each whether its text is no markup, and
    // how many are.
    let mut inline: Vec<bool> = Vec::new();
    let mut literal = 0usize;
    let close = |open: &mut Vec<(usize, usize)>, depth: usize| {
        while open.last().is_some_and(|&(_, d)| d > depth) {
            open.pop();
        }
    };
    // Inside a code block or the frontmatter.
    let mut code = false;
    // An inline footnote, `^[…]`, is an element too: its `[` and `]`.
    let footnotes = Numbers::new(text);
    // A `==` inside a bare link is the link's (MD17).
    let bare: Vec<Range<usize>> = links(text).into_iter().map(|b| b.range).collect();
    let notes = footnotes.inline();
    let at = |r: &Range<usize>, of: fn(&Inline) -> usize| {
        let i = notes.partition_point(|f| of(f) < r.start);
        notes.get(i).is_some_and(|f| of(f) == r.start)
    };
    for (event, range) in events(text) {
        // An event running over a line (code, math, HTML) ends the line's
        // open marks, as a line break does: no pair crosses a line.
        if !matches!(event, Event::Start(_) | Event::End(_)) && text[range.clone()].contains('\n') {
            open.clear();
        }
        match &event {
            Event::Text(_) if at(&range, |f| f.open) => inline.push(false),
            Event::Text(_) if at(&range, |f| f.close) => {
                literal -= usize::from(inline.pop() == Some(true));
                close(&mut open, inline.len());
            }
            Event::Start(tag) => match inline_tag(tag) {
                Some(no_markup) => {
                    literal += usize::from(no_markup);
                    inline.push(no_markup);
                }
                None => {
                    open.clear();
                    inline.clear();
                    literal = 0;
                    code = matches!(tag, Tag::CodeBlock(_) | Tag::MetadataBlock(_));
                }
            },
            Event::End(_) if !inline.is_empty() => {
                literal -= usize::from(inline.pop() == Some(true));
                close(&mut open, inline.len());
            }
            Event::End(_) | Event::SoftBreak | Event::HardBreak => {
                open.clear();
                code = false;
            }
            Event::Text(t) if !code && literal == 0 && text.get(range.clone()) == Some(&**t) => {
                runs(text, range, inline.len(), &bare, &mut open, &mut found);
            }
            _ => {}
        }
    }
    found.sort_unstable_by_key(|m| m.at);
    found
}

/// For an inline element, whether its text is no markup (an autolink's
/// address, a `[[link]]`'s target); `None` for a block.
fn inline_tag(tag: &Tag<'_>) -> Option<bool> {
    match tag {
        Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::Superscript | Tag::Subscript => {
            Some(false)
        }
        Tag::Image { .. } => Some(false),
        Tag::Link { link_type, .. } => Some(matches!(
            link_type,
            LinkType::Autolink | LinkType::Email | LinkType::WikiLink { has_pothole: false }
        )),
        _ => None,
    }
}

/// The marks in the text event at `range`, at element depth `depth`,
/// none in the bare links `bare`.
#[expect(
    clippy::indexing_slicing,
    reason = "at < range.end, a range of text from the parser; start >= 1 before start - 1"
)]
fn runs(
    text: &str,
    range: Range<usize>,
    depth: usize,
    bare: &[Range<usize>],
    open: &mut Vec<(usize, usize)>,
    found: &mut Vec<Mark>,
) {
    let bytes = text.as_bytes();
    let mut at = range.start;
    while at < range.end {
        if bytes[at] != b'=' {
            at += 1;
            continue;
        }
        let start = at;
        while at < range.end && bytes[at] == b'=' {
            at += 1;
        }
        // Exactly two, and the whole run as written: a `=` of another
        // event next to it, or an escaped first one (`\==`, an odd count
        // of `\` before it; the parser drops the `\`), makes it no mark.
        let alone = (start == 0 || bytes[start - 1] != b'=') && bytes.get(at) != Some(&b'=');
        let slashes = bytes[..start]
            .iter()
            .rev()
            .take_while(|&&b| b == b'\\')
            .count();
        let i = bare.partition_point(|b| b.end <= start);
        let linked = bare.get(i).is_some_and(|b| b.start <= start);
        if at - start != 2 || !alone || slashes % 2 == 1 || linked {
            continue;
        }
        let blank = |c: Option<char>| c.is_none_or(char::is_whitespace);
        let opens = !blank(text[at..].chars().next());
        let closes = !blank(text[..start].chars().next_back());
        match open.last() {
            Some(&(o, d)) if closes && d == depth => {
                open.pop();
                let end = start + 2;
                found.push(Mark {
                    at: o,
                    open: true,
                    end,
                });
                found.push(Mark {
                    at: start,
                    open: false,
                    end,
                });
            }
            _ if opens => open.push((start, depth)),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The highlighted texts, as written between their marks.
    fn highlighted(text: &str) -> Vec<&str> {
        let marks = marks(text);
        let mut stack = Vec::new();
        let mut got = Vec::new();
        for m in marks {
            if m.open {
                stack.push(m.at + 2);
            } else {
                got.push(&text[stack.pop().unwrap()..m.at]);
            }
        }
        got.sort_unstable();
        got
    }

    #[test]
    fn pairs_as_obsidian_has_them() {
        assert_eq!(highlighted("a ==b c== d"), ["b c"]);
        assert_eq!(highlighted("==a *b* c=="), ["a *b* c"]);
        assert_eq!(highlighted("a==b==c"), ["b"]);
        assert_eq!(highlighted("==a== https://a.org/?x==1&y==2"), ["a"]);
        assert_eq!(highlighted("^[==a==] ==b ^[c] d=="), ["a", "b ^[c] d"]);
        assert_eq!(highlighted("\\\\==a=="), ["a"]);
        assert_eq!(highlighted("==a ==b== c=="), ["a ==b== c", "b"]);
        assert_eq!(highlighted("# ==T==\n\n| ==x== |\n|-|\n"), ["T", "x"]);
        assert_eq!(highlighted("[==l==](u) [[==w==|==s==]]"), ["l", "s"]);
        for text in [
            "== a ==",
            "==a",
            "===a===",
            "\\==a==",
            "=\\==a==",
            "&#61;=a==",
            "`==a==`",
            "    ==a==",
            "```\n==a==\n```",
            "---\nk: ==a==\n---\n",
            "*a ==b* c==",
            "==a *b== c*",
            "==a\nb==",
            "==a `b\nc` d==",
            "==a ^[b== c]",
            "^[a ==b] c==",
            "==a\n\nb==",
            "<https://x/==a==>",
            "[[==w==]]",
            "> [!secret] ==t\n> body==",
        ] {
            assert_eq!(highlighted(text), Vec::<&str>::new(), "{text:?}");
        }
    }

    proptest::proptest! {
        /// Every pair is in one line of written text, outside code: the
        /// marks are `==` as written, an open one before its close.
        #[test]
        fn pairs_never_cross_a_line_or_code(
            text in "[=a `*\\[\\]\n>|-]{0,40}"
        ) {
            let mut code = Vec::new();
            let mut block = false;
            for (event, range) in events(&text) {
                match event {
                    Event::Start(Tag::CodeBlock(_)) => block = true,
                    Event::End(pulldown_cmark::TagEnd::CodeBlock) => block = false,
                    Event::Text(_) if block => code.push(range),
                    Event::Code(_) => code.push(range),
                    _ => {}
                }
            }
            let marks = marks(&text);
            let mut stack = Vec::new();
            for m in marks {
                proptest::prop_assert_eq!(&text[m.at..m.at + 2], "==");
                proptest::prop_assert!(!code.iter().any(|r| r.contains(&m.at)));
                if m.open {
                    stack.push(m.at);
                } else {
                    let o = stack.pop().unwrap();
                    proptest::prop_assert!(o < m.at);
                    proptest::prop_assert!(!text[o..m.at].contains('\n'), "{:?}", &text[o..m.at]);
                }
            }
            proptest::prop_assert!(stack.is_empty());
        }
    }
}
