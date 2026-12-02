//! Comments, `%%text%%` (Obsidian, decision 0080): where they are, one
//! rule for the viewer, live mode and the index.
//!
//! A delimiter is `%%` written as is in a text event: never in code or
//! the frontmatter, not escaped (`\%%`), and not inside a `[!secret]`
//! body, so what a secret holds changes nothing shown outside it. In a
//! run of `%`, each two are one delimiter (`%%%%` is an empty comment).
//! Delimiters open and close in turn, across lines and blocks, as in
//! Obsidian; one left open runs to the note's end.
//!
//! What lies wholly inside a comment is hidden. Its links and tags are
//! still indexed, as Obsidian indexes them; its headings and `^ids` are
//! not, since nothing can jump to them.

use std::ops::Range;

use pulldown_cmark::{Event, Tag, TagEnd};

use super::callout::{in_spans, secret_spans};
use super::events;

/// The comments in `text`, a Markdown note, in order: each from its
/// opening `%%` to past its closing one, or to the note's end.
#[expect(
    clippy::indexing_slicing,
    reason = "at < range.end, a range of text from the parser; start <= at; chunks(2) is never empty"
)]
pub fn comments(text: &str) -> Vec<Range<usize>> {
    // Most notes have none: no parse for them.
    if !text.contains("%%") {
        return Vec::new();
    }
    let bytes = text.as_bytes();
    let mut delimiters = Vec::new();
    let mut code = false;
    for (event, range) in events(text) {
        match &event {
            Event::Start(Tag::CodeBlock(_) | Tag::MetadataBlock(_)) => code = true,
            Event::End(TagEnd::CodeBlock | TagEnd::MetadataBlock(_)) => code = false,
            Event::Text(t) if !code && text.get(range.clone()) == Some(&**t) => {
                let mut at = range.start;
                while at < range.end {
                    if bytes[at] != b'%' {
                        at += 1;
                        continue;
                    }
                    let mut start = at;
                    while at < range.end && bytes[at] == b'%' {
                        at += 1;
                    }
                    // An escaped first `%` (an odd count of `\` before
                    // it; the parser drops the `\`) is text.
                    let slashes = bytes[..start]
                        .iter()
                        .rev()
                        .take_while(|&&b| b == b'\\')
                        .count();
                    if slashes % 2 == 1 {
                        start += 1;
                    }
                    while start + 2 <= at {
                        delimiters.push(start);
                        start += 2;
                    }
                }
            }
            _ => {}
        }
    }
    // Read only when a note has comments: finding secrets parses again.
    if !delimiters.is_empty() {
        // Each delimiter one search (MD22: no scan of every secret).
        let secrets = secret_spans(text);
        delimiters.retain(|&at| !in_spans(&secrets, at));
    }
    delimiters
        .chunks(2)
        .map(|pair| match pair {
            [open, close] => *open..close + 2,
            _ => pair[0]..text.len(),
        })
        .collect()
}

/// Whether `range`, its final line breaks left out, lies wholly inside
/// one of `comments` (sorted, as `comments` gives them).
pub fn hidden(comments: &[Range<usize>], text: &str, range: &Range<usize>) -> bool {
    let end = range.start
        + text
            .get(range.clone())
            .map_or(0, |t| t.trim_end_matches(['\n', '\r']).len());
    let i = comments.partition_point(|c| c.end <= range.start);
    comments
        .get(i)
        .is_some_and(|c| c.start <= range.start && end <= c.end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<&str> {
        comments(text).into_iter().map(|r| &text[r]).collect()
    }

    #[test]
    fn delimiters_open_and_close_in_turn() {
        assert_eq!(found("a %%b%% c %% d %%"), ["%%b%%", "%% d %%"]);
        assert_eq!(found("%%\nx\n\n- y\n%% z"), ["%%\nx\n\n- y\n%%"]);
        assert_eq!(found("a %%%% b %%%"), ["%%%%", "%%%"]);
        assert_eq!(found("a %% open\n\nrest"), ["%% open\n\nrest"]);
        assert_eq!(found("\\%%a%% %%b%%"), ["%% %%", "%%"]);
        assert_eq!(found("\\\\%%a%%"), ["%%a%%"]);
        for text in [
            "`%%a%%`",
            "```\n%%\n```",
            "---\nk: %%\n---\nx",
            "a % b",
            "&#37;%a",
        ] {
            assert_eq!(found(text), Vec::<&str>::new(), "{text:?}");
        }
        // A secret's body holds no delimiter.
        assert_eq!(
            found("> [!secret] %%t\n> b %% c\n\nd"),
            ["%%t\n> b %% c\n\nd"]
        );
        assert_eq!(found("> [!secret]\n> %%b%%\n"), Vec::<&str>::new());
    }

    #[test]
    fn hidden_is_wholly_inside() {
        let text = "a %%b\n\nc%% d\n";
        let c = comments(text);
        assert!(hidden(&c, text, &(2..5)));
        assert!(hidden(&c, text, &(7..10)));
        assert!(!hidden(&c, text, &(0..6)));
        assert!(!hidden(&c, text, &(7..13)));
    }
}
