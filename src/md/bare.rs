//! Bare links (GitHub's extended autolinks, decision 0080): `https://`,
//! `http://` and `www.` in text, found where GitHub finds them, one rule
//! for the viewer and live mode. pulldown-cmark has none.
//!
//! - **Where:** in a text event written as is, never in code, the
//!   frontmatter or another link, and not past a comment's `%%`; at a
//!   line's start, after a blank or after `*`, `_`, `~` or `(`.
//! - **What:** the scheme or `www.`, a valid domain (letters, digits, `-`
//!   and `_` in parts split by `.`, at least two parts, no `_` in the last
//!   two), then anything up to a blank or `<`.
//! - **Its end,** as on GitHub: a trailing `?!.,:*_~` is left out, a
//!   trailing `)` while the link has more `)` than `(`, and a trailing
//!   `&name;` entity.
//!
//! A bare link is kept only if its target (`https://` before `www.`)
//! passes `md::link::clickable` (decision 0054): it is drawn as a link
//! and opens with Ctrl+click, or it is text.

use std::ops::Range;

use pulldown_cmark::{Event, Tag, TagEnd};
use zeroize::Zeroizing;

use super::comment::comments;
use super::link::clickable;
use super::{events, push_wiped};

/// The longest domain read, in bytes (DNS's limit).
const MAX_DOMAIN: usize = 253;

/// A bare link: where it is written, and whether it starts with `www.`
/// (opened as `https://`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bare {
    pub range: Range<usize>,
    pub www: bool,
}

impl Bare {
    /// Its target in `text`: as written, `https://` before a `www.` one.
    pub fn target(&self, text: &str) -> Zeroizing<String> {
        let mut target = Zeroizing::new(String::with_capacity(self.range.len() + 8));
        if self.www {
            target.push_str("https://");
        }
        push_wiped(&mut target, &text[self.range.clone()]);
        target
    }
}

/// The bare links in `text`, a Markdown note, in order.
pub fn links(text: &str) -> Vec<Bare> {
    // Most notes have none: no parse for them.
    if !text.contains("www.") && !text.contains("://") {
        return Vec::new();
    }
    let comments = comments(text);
    let mut found = Vec::new();
    let mut code = false;
    let mut links = 0usize;
    for (event, range) in events(text) {
        match &event {
            Event::Start(Tag::CodeBlock(_) | Tag::MetadataBlock(_)) => code = true,
            Event::End(TagEnd::CodeBlock | TagEnd::MetadataBlock(_)) => code = false,
            Event::Start(Tag::Link { .. } | Tag::Image { .. }) => links += 1,
            Event::End(TagEnd::Link | TagEnd::Image) => links = links.saturating_sub(1),
            Event::Text(t) if !code && links == 0 && text.get(range.clone()) == Some(&**t) => {
                // Each part outside comments on its own: no link reaches
                // into one.
                let mut at = range.start;
                let i = comments.partition_point(|c| c.end <= at);
                for c in comments
                    .get(i..)
                    .unwrap_or_default()
                    .iter()
                    .take_while(|c| c.start < range.end)
                {
                    scan(text, at..c.start.max(at), &mut found);
                    at = c.end.max(at);
                }
                if at < range.end {
                    scan(text, at..range.end, &mut found);
                }
            }
            _ => {}
        }
    }
    found
}

/// The bare links in `text[range]`, which holds no other markup.
fn scan(text: &str, range: Range<usize>, found: &mut Vec<Bare>) {
    let mut at = range.start;
    while at < range.end {
        let rest = &text[at..range.end];
        let head = ["https://", "http://", "www."].into_iter().find(|h| {
            rest.as_bytes()
                .get(..h.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(h.as_bytes()))
        });
        let before = text[..at].chars().next_back();
        let starts = before.is_none_or(|c| c.is_whitespace() || "*_~(".contains(c));
        if let (Some(head), true) = (head, starts)
            && let Some(end) = link_end(text, at, head, range.end)
        {
            let bare = Bare {
                range: at..end,
                www: head == "www.",
            };
            if clickable(&bare.target(text)) {
                found.push(bare);
            }
            // Past it either way, as GitHub reads one link there: no
            // later start inside it is scanned again (MD22).
            at = end;
            continue;
        }
        at += rest.chars().next().map_or(1, char::len_utf8);
    }
}

/// Where a link starting at `start` with `head` ends, GitHub's way;
/// `None` if its domain is not valid.
#[expect(
    clippy::indexing_slicing,
    reason = "end < limit <= text.len(); parts has at least 2 entries; amp >= 1 before amp - 1"
)]
fn link_end(text: &str, start: usize, head: &str, limit: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let domain_start = if head == "www." {
        start
    } else {
        start + head.len()
    };
    // A domain has at most `MAX_DOMAIN` bytes: one longer is none, so no
    // scan runs far (MD22).
    let mut end = domain_start;
    while end < limit && (bytes[end].is_ascii_alphanumeric() || b"-_.".contains(&bytes[end])) {
        if end - domain_start > MAX_DOMAIN {
            return None;
        }
        end += 1;
    }
    let domain = text[domain_start..end].trim_end_matches('.');
    let parts: Vec<&str> = domain.split('.').collect();
    let valid = parts.len() >= 2
        && parts.iter().all(|p| !p.is_empty())
        && parts[parts.len() - 2..].iter().all(|p| !p.contains('_'));
    if !valid {
        return None;
    }
    // Then anything up to a blank or `<`.
    let rest = &text[end..limit];
    end += rest
        .find(|c: char| c.is_whitespace() || c == '<')
        .unwrap_or(rest.len());
    // Trailing punctuation, unbalanced `)` and an entity left out; the
    // brackets counted once (MD22).
    let open = text[start..end].matches('(').count();
    let mut close = text[start..end].matches(')').count();
    loop {
        let link = &text[start..end];
        match link.as_bytes().last() {
            Some(b'?' | b'!' | b'.' | b',' | b':' | b'*' | b'_' | b'~') => end -= 1,
            Some(b')') if close > open => {
                close -= 1;
                end -= 1;
            }
            Some(b';') => {
                let name = link[..link.len() - 1]
                    .bytes()
                    .rev()
                    .take_while(u8::is_ascii_alphanumeric)
                    .count();
                let amp = link.len() - 1 - name;
                if name > 0 && amp > 0 && link.as_bytes()[amp - 1] == b'&' {
                    end = start + amp - 1;
                } else {
                    break;
                }
            }
            _ => break,
        }
    }
    Some(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<&str> {
        links(text).into_iter().map(|b| &text[b.range]).collect()
    }

    /// GitHub's spec examples for extended autolinks (www, http and
    /// https), each found as GitHub finds it.
    #[test]
    fn as_github_finds_them() {
        for (text, want) in [
            ("www.commonmark.org", "www.commonmark.org"),
            (
                "Visit www.commonmark.org/help for more information.",
                "www.commonmark.org/help",
            ),
            ("Visit www.commonmark.org.", "www.commonmark.org"),
            ("Visit www.commonmark.org/a.b.", "www.commonmark.org/a.b"),
            (
                "www.google.com/search?q=Markup+(business)",
                "www.google.com/search?q=Markup+(business)",
            ),
            (
                "www.google.com/search?q=Markup+(business)))",
                "www.google.com/search?q=Markup+(business)",
            ),
            (
                "(www.google.com/search?q=Markup+(business))",
                "www.google.com/search?q=Markup+(business)",
            ),
            (
                "(www.google.com/search?q=Markup+(business)",
                "www.google.com/search?q=Markup+(business)",
            ),
            (
                "www.google.com/search?q=(business))+ok",
                "www.google.com/search?q=(business))+ok",
            ),
            (
                "www.google.com/search?q=commonmark&hl=en",
                "www.google.com/search?q=commonmark&hl=en",
            ),
            (
                "www.google.com/search?q=commonmark&hl;",
                "www.google.com/search?q=commonmark",
            ),
            ("www.commonmark.org/he<lp", "www.commonmark.org/he"),
            ("http://commonmark.org", "http://commonmark.org"),
            (
                "(Visit https://encrypted.google.com/search?q=Markup+(business))",
                "https://encrypted.google.com/search?q=Markup+(business)",
            ),
            ("*https://a.org/x*", "https://a.org/x"),
            ("a\nhttps://a.org", "https://a.org"),
        ] {
            assert_eq!(found(text), [want], "{text:?}");
        }
        assert_eq!(
            links("www.a.org")[0].target("www.a.org").as_str(),
            "https://www.a.org"
        );
    }

    #[test]
    fn not_links() {
        for text in [
            "xwww.a.org",
            "a=https://a.org",
            "www.a_b.org",
            "http://localhost",
            "https://",
            "www.",
            "`https://a.org`",
            "```\nhttps://a.org\n```",
            "[https://a.org](https://b.org)",
            "<https://a.org>",
            "---\nk: https://a.org\n---\n",
            "https://a.org/ä",
            "https://a.org/^x",
            "%%https://a.org%%",
        ] {
            assert_eq!(found(text), Vec::<&str>::new(), "{text:?}");
        }
        assert_eq!(found("https://a.org/x%%c%%"), ["https://a.org/x"]);
        assert_eq!(
            found("%%a *b* https://a.org%% https://c.org"),
            ["https://c.org"]
        );
    }
}
