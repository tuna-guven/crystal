//! Footnotes (`[^1]`, decision 0080): their numbers, as GitHub gives them,
//! one rule for the viewer and live mode. A reference to a label no
//! definition has stays text: the parser leaves it as written.

use pulldown_cmark::{Event, Tag};
use zeroize::Zeroizing;

use super::callout::{in_spans, secret_spans};
use super::{events, push_wiped};

/// An inline footnote, `^[text]` (Obsidian): where its `^`, its `[` and
/// its closing `]` are, and its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inline {
    pub caret: usize,
    pub open: usize,
    pub close: usize,
    pub number: usize,
}

/// Each footnote's number: by first reference, as on GitHub, an inline
/// footnote counting as one where it is written, as in Obsidian; a
/// definition no reference names after those, in the order written.
/// Labels match ignoring case, as the parser matches them. A footnote in
/// a `[!secret]` body counts for nothing, so the numbers shown never tell
/// what one holds (MD22); shown, its reference keeps the number of its
/// label if the note has one elsewhere. Holds note text (the labels): no
/// Debug.
#[derive(Default)]
pub struct Numbers {
    /// Each label (lowercase) and its number, sorted by label.
    numbers: Vec<(Zeroizing<String>, usize)>,
    /// How many footnotes a reference names or are inline: numbers up
    /// to this one.
    referenced: usize,
    /// The inline footnotes, in order.
    inline: Vec<Inline>,
}

/// An inline footnote being read: its `^` and `[`, the tags open around
/// it, and the brackets open in it.
struct Open {
    caret: usize,
    open: usize,
    tags: usize,
    depth: usize,
}

impl Numbers {
    /// The numbers of the footnotes in `text`, a Markdown note.
    pub fn new(text: &str) -> Self {
        // Each reference's label, or `None` for an inline footnote, and
        // where it is.
        let mut refs: Vec<(Option<Zeroizing<String>>, usize)> = Vec::new();
        let mut defs = Vec::new();
        let mut inline = Vec::new();
        let mut open: Option<Open> = None;
        let mut tags = 0usize;
        // A `^` as written ending the last text event: where, and where
        // that event ends.
        let mut caret: Option<(usize, usize)> = None;
        let secrets = secret_spans(text);
        let secret = |at: usize| in_spans(&secrets, at);
        for (event, range) in events(text) {
            let before = caret.take();
            match &event {
                Event::Start(tag) => {
                    tags += 1;
                    if let Tag::FootnoteDefinition(label) = tag
                        && !secret(range.start)
                    {
                        defs.push(key(label));
                    }
                }
                // An inline footnote ends in the element it starts in.
                Event::End(_) => {
                    tags = tags.saturating_sub(1);
                    open = open.filter(|o| o.tags <= tags);
                }
                Event::FootnoteReference(label) if !secret(range.start) => {
                    refs.push((Some(key(label)), range.start));
                }
                Event::Text(t) => {
                    let written = text.get(range.clone()) == Some(&**t);
                    match (&mut open, &**t) {
                        (Some(o), "[") if written => o.depth += 1,
                        (Some(o), "]") if written => {
                            o.depth -= 1;
                            // Closed inside an element opened in it: none.
                            if o.depth == 0 && o.tags < tags {
                                open = None;
                            } else if o.depth == 0 && (secret(o.caret) || secret(range.start)) {
                                // In a secret, or from its title into its
                                // body: none.
                                open = None;
                            } else if o.depth == 0 {
                                refs.push((None, o.caret));
                                inline.push(Inline {
                                    caret: o.caret,
                                    open: o.open,
                                    close: range.start,
                                    number: 0,
                                });
                                open = None;
                            }
                        }
                        (None, "[") if written => {
                            if let Some((at, _)) = before.filter(|&(_, end)| end == range.start) {
                                open = Some(Open {
                                    caret: at,
                                    open: range.start,
                                    tags,
                                    depth: 1,
                                });
                            }
                        }
                        _ => {}
                    }
                    // `\^` is no caret: its event starts past the `\`.
                    let escaped = &**t == "^" && text[..range.start].ends_with('\\');
                    if open.is_none() && written && t.ends_with('^') && !escaped {
                        caret = Some((range.end - 1, range.end));
                    }
                }
                _ => {}
            }
        }
        // Each label once, at its first place; numbered in that order,
        // with the inline footnotes.
        let ends = defs.len();
        let at_end = text.len();
        refs.extend(
            defs.into_iter()
                .zip(0..ends)
                .map(|(k, i)| (Some(k), at_end + i)),
        );
        let mut labels: Vec<(Zeroizing<String>, usize)> = Vec::new();
        let mut firsts = Vec::new();
        for (k, at) in refs {
            match k {
                Some(k) => labels.push((k, at)),
                None => firsts.push(at),
            }
        }
        labels.sort_by(|a, b| (a.0.as_str(), a.1).cmp(&(b.0.as_str(), b.1)));
        labels.dedup_by(|later, first| later.0 == first.0);
        firsts.extend(labels.iter().map(|&(_, at)| at));
        firsts.sort_unstable();
        let number = |at: usize| firsts.binary_search(&at).map_or(0, |i| i + 1);
        let referenced = firsts.partition_point(|&at| at < at_end);
        for (_, at) in &mut labels {
            *at = number(*at);
        }
        for f in &mut inline {
            f.number = number(f.caret);
        }
        Self {
            numbers: labels,
            referenced,
            inline,
        }
    }

    /// The number of the footnote `label`, if the note has it.
    pub fn number(&self, label: &str) -> Option<usize> {
        let key = key(label);
        let i = self
            .numbers
            .binary_search_by(|(k, _)| k.as_str().cmp(key.as_str()))
            .ok()?;
        self.numbers.get(i).map(|n| n.1)
    }

    /// Whether a reference names footnote `number`, or it is inline.
    pub fn referenced(&self, number: usize) -> bool {
        number <= self.referenced
    }

    /// The inline footnotes, in order.
    pub fn inline(&self) -> &[Inline] {
        &self.inline
    }
}

/// `label` in lowercase, the map's key, in zeroizing memory.
fn key(label: &str) -> Zeroizing<String> {
    let mut key = Zeroizing::new(String::with_capacity(label.len()));
    let mut buf = [0; 4];
    for c in label.chars().flat_map(char::to_lowercase) {
        push_wiped(&mut key, c.encode_utf8(&mut buf));
    }
    key
}

/// `number` in superscript digits (`¹²`), as a footnote is drawn.
#[expect(
    clippy::indexing_slicing,
    reason = "a usize prints as ASCII digits only, each 0 to 9"
)]
pub fn superscript(number: usize) -> String {
    const DIGITS: [char; 10] = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];
    number
        .to_string()
        .bytes()
        .map(|d| DIGITS[usize::from(d - b'0')])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// By first reference, case ignored; an unreferenced definition after
    /// them; an undefined reference has none.
    #[test]
    fn numbered_by_first_reference() {
        let n = Numbers::new("a[^b] c[^A] d[^B] e[^x]\n\n[^a]: 1\n[^zz]: 2\n[^b]: 3\n");
        let got: Vec<Option<usize>> = ["b", "a", "zz", "x", "B"]
            .iter()
            .map(|l| n.number(l))
            .collect();
        assert_eq!(got, [Some(1), Some(2), Some(3), None, Some(1)]);
        assert!(n.referenced(2) && !n.referenced(3));
        assert_eq!(superscript(1), "¹");
        assert_eq!(superscript(209), "²⁰⁹");
    }

    /// A footnote in a secret's body takes no number: the ones shown are
    /// the same whatever the secret holds (MD22).
    #[test]
    fn secrets_take_no_numbers() {
        let plain = "a[^a] ^[i] b\n\n[^a]: x\n[^b]: y\n";
        let with = "a[^a] ^[i] b\n\n> [!secret]\n> [^b] ^[j] [^c]\n> [^c]: z\n\n[^a]: x\n[^b]: y\n";
        let (p, w) = (Numbers::new(plain), Numbers::new(with));
        for label in ["a", "b"] {
            assert_eq!(p.number(label), w.number(label), "{label}");
        }
        assert!(!w.referenced(3) && w.number("c").is_none());
        assert_eq!(w.inline().len(), 1);
        // One from a secret's title into its body is none either.
        assert!(
            Numbers::new("> [!secret] t ^[a\n> b] c\n")
                .inline()
                .is_empty()
        );
    }

    /// `^[text]`, as Obsidian has it: numbered with the references in
    /// the order written; not without its `]`, not across elements, not
    /// escaped, not in code or before a link.
    #[test]
    fn inline_footnotes() {
        let text = "a^[n [x] *e*] b[^r] c^[two\nlines] ^[*a] b*\n\n\\^[e] `^[c]` ^[[w]] ^[l](u) ^[open\n\n[^r]: d\n";
        let n = Numbers::new(text);
        let got: Vec<(&str, usize)> = n
            .inline()
            .iter()
            .map(|f| (&text[f.open + 1..f.close], f.number))
            .collect();
        assert_eq!(got, [("n [x] *e*", 1), ("two\nlines", 3)]);
        assert_eq!(n.number("r"), Some(2));
        assert!(n.referenced(3));
        let f = n.inline()[0];
        assert_eq!(
            (&text[f.caret..f.caret + 1], &text[f.close..f.close + 1]),
            ("^", "]")
        );
    }
}
