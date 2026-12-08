//! Search (decisions 0087, 0092): what `search --text`, `--tags` and
//! `--linked` find, alone or combined, for the shell's output and the
//! search panel (`screens::search_panel`) alike. Terminal-free.
//! Results are note numbers, tag entries and byte ranges into note bodies,
//! never copies of note text: the text is cut out only while it is printed
//! or drawn, into the shell's zeroizing lines or the screen's grid.

use std::cmp::Ordering;
use std::ops::Range;

use zeroize::Zeroizing;

use crate::md::callout::secret_spans;
use crate::md::render::{Kind as Type, shown};
use crate::notes::index::{Found, Notes, TagEntry, cmp_ci};

/// Most matching lines a text search shows, and per note.
pub const MAX_LINES: usize = 100;
pub const MAX_LINES_PER_NOTE: usize = 3;
/// Characters of context shown before a match.
const CONTEXT: usize = 30;
/// Characters of a matching line shown.
const SNIPPET: usize = 100;

/// A kind of search: a flag in the shell, a field of the search panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Names and note text, ignoring case.
    Text,
    /// Tags, and the notes with one.
    Tags,
    /// A note's links, both ways, as Obsidian's local graph.
    Linked,
}

impl Kind {
    /// In the order the screen shows them.
    pub const ALL: [Kind; 3] = [Kind::Text, Kind::Tags, Kind::Linked];

    /// The flag that asks for it in the shell.
    pub fn from_flag(flag: &str) -> Option<Kind> {
        match flag {
            "--text" => Some(Kind::Text),
            "--tags" => Some(Kind::Tags),
            "--linked" => Some(Kind::Linked),
            _ => None,
        }
    }

    /// Its name on the screen.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Text => "Text",
            Kind::Tags => "Tags",
            Kind::Linked => "Linked",
        }
    }
}

/// A matching line of a note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Snip {
    /// `shown`: the part of the body to show, at most `SNIPPET`
    /// characters, trimmed; `matched`: the match, which may run past it.
    Line {
        shown: Range<usize>,
        matched: Range<usize>,
    },
    /// A hit inside a `[!secret]` callout (MD11): one per callout, so how
    /// many of its lines match does not show, and never its text.
    Secret,
}

/// A note a text search found: by its name, its lines, or both.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub note: usize,
    pub lines: Vec<Snip>,
}

/// What a text search found, in note order.
#[derive(Debug, PartialEq, Eq)]
pub struct TextHits {
    pub hits: Vec<Hit>,
    /// `MAX_LINES` were reached: more may match.
    pub more: bool,
}

/// What a note links to and what links to it, each by shown name.
#[derive(Debug, PartialEq, Eq)]
pub struct Linked {
    pub to: Vec<usize>,
    pub from: Vec<usize>,
}

/// A combined search (decision 0092): a note must match every filter
/// given. `None` filters nothing, and so does an empty needle.
#[derive(Clone, Copy, Default)]
pub struct Filter<'q> {
    /// Its shown name or text holds this.
    pub text: Option<&'q Needle>,
    /// It has this tag (with or without `#`, any case) or one below it.
    pub tag: Option<&'q str>,
    /// It links to this note or this note links to it (the note itself
    /// left out).
    pub linked: Option<usize>,
}

/// What a search looks for, lowercase, with its Knuth-Morris-Pratt table:
/// finding it takes time linear in the text and the query, whatever both
/// hold, so no query, however long or repetitive, stalls the search
/// screen (which searches again on every key) or auto-lock on a large
/// note (review SC19). In wiped buffers, as it is what was typed, which
/// can be note text; no Debug.
pub struct Needle {
    chars: Zeroizing<Vec<char>>,
    /// `fail[i]`: the length of the longest proper prefix of
    /// `chars[..=i]` that is also a suffix of it.
    fail: Zeroizing<Vec<usize>>,
}

#[cfg(not(test))]
crate::notes::model::assert_not_impl!(Needle: std::fmt::Debug, std::fmt::Display);

impl Needle {
    pub fn new(query: &str) -> Self {
        let chars: Zeroizing<Vec<char>> =
            Zeroizing::new(query.chars().flat_map(char::to_lowercase).collect());
        let mut fail = Zeroizing::new(vec![0; chars.len()]);
        let mut k = 0;
        for i in 1..chars.len() {
            while k > 0 && chars[i] != chars[k] {
                k = fail[k - 1];
            }
            if chars[i] == chars[k] {
                k += 1;
            }
            fail[i] = k;
        }
        Self { chars, fail }
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    /// Where the needle first matches in `hay`, ignoring case, without a
    /// lowercase copy of `hay`: its lowercase characters are matched as
    /// they come. The range covers whole characters of `hay`, from the one
    /// whose lowercase form holds the match's first character to the one
    /// holding its last. An empty needle matches at 0.
    pub fn find(&self, hay: &str) -> Option<Range<usize>> {
        let m = self.chars.len();
        if m == 0 {
            return Some(0..0);
        }
        // How many of the needle's characters match so far: below `m`
        // whenever it indexes, as reaching `m` returns.
        let mut q = 0;
        for (at, c) in hay.char_indices() {
            for (k, lower) in c.to_lowercase().enumerate() {
                while q > 0 && self.chars[q] != lower {
                    q = self.fail[q - 1];
                }
                if self.chars[q] == lower {
                    q += 1;
                }
                if q == m {
                    return Some(match_start(hay, at, k + 1, m)..at + c.len_utf8());
                }
            }
        }
        None
    }
}

/// Where a match of `m` lowercase characters starts that ends with the
/// `used`th lowercase character of the character at byte `at`: back over
/// whole characters of `hay`, at most `m` of them, once per search.
fn match_start(hay: &str, at: usize, used: usize, m: usize) -> usize {
    let mut left = m.saturating_sub(used);
    let mut start = at;
    for (before, c) in hay[..at].char_indices().rev() {
        if left == 0 {
            break;
        }
        start = before;
        left = left.saturating_sub(c.to_lowercase().count());
    }
    start
}

/// Orders notes by shown name (without a text note's `.txt`), ignoring
/// case.
pub fn cmp_shown(a: &str, b: &str) -> Ordering {
    cmp_ci(shown(a).0, shown(b).0)
}

fn by_shown_name(notes: &Notes, list: &mut [usize]) {
    list.sort_by(|&a, &b| cmp_shown(notes.name(a), notes.name(b)));
}

/// A note by the name the shell shows (decision 0038): `todo` also finds
/// the text note stored as `todo.txt`, when no note is named `todo`.
/// Typing `.txt` still works. Links keep Obsidian's rule (`[[todo.txt]]`),
/// so `Notes::find` is not changed.
pub fn note_named(notes: &Notes, name: &str) -> Found {
    match notes.find(name) {
        Found::None if shown(name).1 == Type::Markdown => {
            let mut stored = Zeroizing::new(String::with_capacity(name.len() + 4));
            stored.push_str(name);
            stored.push_str(".txt");
            notes.find(&stored)
        }
        found => found,
    }
}

/// The notes `among`, in their order, whose shown name or text holds
/// `needle`, with up to `MAX_LINES_PER_NOTE` matching lines each and
/// `MAX_LINES` in all. An empty needle finds nothing.
fn text_in(notes: &Notes, needle: &Needle, among: impl IntoIterator<Item = usize>) -> TextHits {
    let mut hits = Vec::new();
    let mut lines = 0;
    if needle.is_empty() {
        return TextHits { hits, more: false };
    }
    for note in among {
        if lines >= MAX_LINES {
            break;
        }
        let (name, kind) = shown(notes.name(note));
        let name_hit = needle.find(name).is_some();
        let body = notes.note(note).body.as_str();
        let max = MAX_LINES_PER_NOTE.min(MAX_LINES - lines);
        let found = matching_lines(body, kind, needle, max);
        if !name_hit && found.is_empty() {
            continue;
        }
        lines += found.len();
        hits.push(Hit { note, lines: found });
    }
    TextHits {
        hits,
        more: lines >= MAX_LINES,
    }
}

/// A combined search (decision 0092): the notes matching every filter
/// given, by shown name; with text, its matching lines under the same
/// bounds as `text`, looked for only in the notes the tag and the link
/// left. No filter finds nothing.
pub fn filtered(notes: &Notes, filter: &Filter) -> TextHits {
    let text = filter.text.filter(|needle| !needle.is_empty());
    let mut among: Option<Vec<usize>> = filter.tag.map(|tag| notes.tagged(tag).to_vec());
    if let Some(note) = filter.linked.filter(|&note| note < notes.len()) {
        let mut near = notes.links_from(note);
        near.extend(notes.backlinks(note));
        near.sort_unstable();
        near.dedup();
        among = Some(match among {
            Some(list) => list
                .into_iter()
                .filter(|i| near.binary_search(i).is_ok())
                .collect(),
            None => near,
        });
    } else if filter.linked.is_some() {
        // A note past the end links nowhere.
        among = Some(Vec::new());
    }
    let mut among = match (among, text) {
        (Some(list), _) => list,
        (None, Some(_)) => (0..notes.len()).collect(),
        (None, None) => Vec::new(),
    };
    by_shown_name(notes, &mut among);
    match text {
        Some(needle) => text_in(notes, needle, among),
        None => TextHits {
            hits: among
                .into_iter()
                .map(|note| Hit {
                    note,
                    lines: Vec::new(),
                })
                .collect(),
            more: false,
        },
    }
}

/// Up to `max` lines of `body` that hold `needle`. A hit in a
/// `[!secret]` callout's body is one `Secret` per callout (MD11); the
/// callouts are found only once a line matches, so most notes are never
/// parsed (linear in the body, MD22).
fn matching_lines(body: &str, kind: Type, needle: &Needle, max: usize) -> Vec<Snip> {
    let mut out = Vec::new();
    let mut secrets: Option<Vec<Range<usize>>> = None;
    let mut last_secret = None;
    let mut start = 0;
    for raw in body.split_inclusive('\n') {
        if out.len() >= max {
            break;
        }
        let line_start = start;
        start += raw.len();
        let line = raw.trim_end_matches(['\n', '\r']);
        let Some(matched) = needle.find(line) else {
            continue;
        };
        let spans = secrets.get_or_insert_with(|| match kind {
            Type::Markdown => secret_spans(body),
            Type::Plain => Vec::new(),
        });
        let at = line_start + matched.start;
        let i = spans.partition_point(|r| r.end <= at);
        match spans.get(i).filter(|r| r.start <= at) {
            Some(_) if last_secret == Some(i) => {}
            Some(_) => {
                last_secret = Some(i);
                out.push(Snip::Secret);
            }
            None => {
                let shown = snippet(line, matched.start);
                out.push(Snip::Line {
                    shown: line_start + shown.start..line_start + shown.end,
                    matched: line_start + matched.start..line_start + matched.end,
                });
            }
        }
    }
    out
}

/// The part of `line` around byte `at` to show: `CONTEXT` characters
/// before it, `SNIPPET` in all, without spaces at either end.
fn snippet(line: &str, at: usize) -> Range<usize> {
    let start = line[..at]
        .char_indices()
        .rev()
        .nth(CONTEXT)
        .map_or(0, |(i, _)| i);
    let end = line[start..]
        .char_indices()
        .nth(SNIPPET)
        .map_or(line.len(), |(i, _)| start + i);
    let cut = &line[start..end];
    let lead = cut.len() - cut.trim_start().len();
    let start = start + lead;
    start..start + cut.trim().len()
}

/// `search --tags`: the tags whose name holds `needle` (without `#`),
/// parents before the tags below them; an empty needle: every tag.
pub fn tags<'n>(notes: &'n Notes, needle: &Needle) -> Vec<&'n TagEntry> {
    let mut tags = notes.tags();
    tags.retain(|tag| needle.find(&tag.shown).is_some());
    tags
}

/// The notes with the tag `tag` (with or without `#`, any case) or one
/// below it (LK7), by shown name.
pub fn tagged(notes: &Notes, tag: &str) -> Vec<usize> {
    let mut list = notes.tagged(tag).to_vec();
    by_shown_name(notes, &mut list);
    list
}

/// The notes whose shown name holds `needle`, by shown name: the
/// screen's choices for `Linked`.
pub fn names(notes: &Notes, needle: &Needle) -> Vec<usize> {
    let mut list: Vec<usize> = (0..notes.len())
        .filter(|&i| needle.find(shown(notes.name(i)).0).is_some())
        .collect();
    by_shown_name(notes, &mut list);
    list
}

/// `search --linked`: the notes `note` links to and those that link to
/// it, wiki and Markdown links alike, one step away (Obsidian's local
/// graph at depth 1).
pub fn linked(notes: &Notes, note: usize) -> Linked {
    let mut to = notes.links_from(note);
    let mut from = notes.backlinks(note);
    by_shown_name(notes, &mut to);
    by_shown_name(notes, &mut from);
    Linked { to, from }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::index::tests::{note, notes, sample};

    /// Text alone.
    fn text(n: &Notes, needle: &Needle) -> TextHits {
        filtered(
            n,
            &Filter {
                text: Some(needle),
                ..Filter::default()
            },
        )
    }

    /// The text a range of note `i` covers.
    fn at<'n>(n: &'n Notes, i: usize, r: &Range<usize>) -> &'n str {
        &n.note(i).body.as_str()[r.clone()]
    }

    #[test]
    fn case_insensitive_matching() {
        let find = |query: &str, hay: &str| Needle::new(query).find(hay);
        assert_eq!(find("ÜBER", "Das ist über alles"), Some(8..13));
        assert_eq!(find("über", "Das ist ÜBER"), Some(8..13));
        assert_eq!(find("ÜBER", "nothing"), None);
        assert_eq!(find("", "abc"), Some(0..0));
        assert!(Needle::new("").is_empty());
        // `İ` lowercases to `i` and a combining dot: a match of either
        // covers the whole `İ`.
        assert_eq!(find("i", "xİy"), Some(1..3));
        assert_eq!(find("\u{307}y", "xİy"), Some(1..4));
        assert_eq!(find("xi\u{307}", "xİy"), Some(0..3));
        assert_eq!(find("abc", "ab"), None);
        // A partial match falls back to the right place.
        assert_eq!(find("aab", "aaab"), Some(1..4));
        assert_eq!(find("abab", "abacabab"), Some(4..8));
    }

    /// Linear time (review SC19): a long query that almost matches
    /// everywhere in a large note, the worst case of matching from every
    /// start (about 4·10⁹ steps), takes about 2·10⁶.
    #[test]
    fn matching_is_linear() {
        let query = format!("{}b", "a".repeat(4000));
        let hay = "a".repeat(1 << 20);
        assert_eq!(Needle::new(&query).find(&hay), None);
        let hay = format!("{hay}b");
        let end = hay.len();
        assert_eq!(Needle::new(&query).find(&hay), Some(end - 4001..end));
    }

    /// Matching from every start, the obvious way, as a reference.
    fn naive(query: &str, hay: &str) -> Option<Range<usize>> {
        let needle: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
        hay.char_indices().find_map(|(at, _)| {
            let mut wanted = needle.iter().peekable();
            for (i, c) in hay[at..].char_indices() {
                for lower in c.to_lowercase() {
                    if wanted.next() != Some(&lower) {
                        return None;
                    }
                    if wanted.peek().is_none() {
                        return Some(at..at + i + c.len_utf8());
                    }
                }
            }
            None
        })
    }

    proptest::proptest! {
        /// The same answers as the reference, with upper and lower case
        /// and characters of several bytes.
        #[test]
        fn matching_agrees_with_the_obvious_way(
            query in "[aAbBß]{1,5}",
            hay in "[aAbBßẞ ]{0,40}",
        ) {
            proptest::prop_assert_eq!(Needle::new(&query).find(&hay), naive(&query, &hay));
        }
    }

    #[test]
    fn text_finds_names_and_lines() {
        let n = sample();
        let found = text(&n, &Needle::new("IDEAS"));
        let shown: Vec<(usize, Vec<&str>)> = found
            .hits
            .iter()
            .map(|h| {
                let lines = h
                    .lines
                    .iter()
                    .map(|s| match s {
                        Snip::Line { shown, matched } => {
                            assert_eq!(at(&n, h.note, matched).to_lowercase(), "ideas");
                            at(&n, h.note, shown)
                        }
                        Snip::Secret => "[secret]",
                    })
                    .collect();
                (h.note, lines)
            })
            .collect();
        assert_eq!(
            shown,
            [
                (3, vec!["Other ideas, #Home."]),
                (2, vec![]),
                (0, vec!["See [[ideas]]."])
            ],
            "by shown name"
        );
        assert!(!found.more);
        assert!(
            text(&n, &Needle::new("")).hits.is_empty(),
            "an empty search finds nothing"
        );
        assert!(
            text(&n, &Needle::new("txt")).hits.is_empty(),
            "no hidden .txt"
        );
    }

    /// One `Secret` per callout, never its text; outside it, and in a text
    /// note, lines as written.
    #[test]
    fn text_hides_secrets() {
        let n = notes(vec![
            note(
                1,
                "",
                "bank",
                "> [!secret] the key\n> key 4321\n> more key\n\npin key\n",
            ),
            note(2, "", "plain.txt", "> [!secret] x\n> key 9876"),
        ]);
        let found = text(&n, &Needle::new("key"));
        let lines: Vec<Vec<&str>> = found
            .hits
            .iter()
            .map(|h| {
                h.lines
                    .iter()
                    .map(|s| match s {
                        Snip::Line { shown, .. } => at(&n, h.note, shown),
                        Snip::Secret => "[secret]",
                    })
                    .collect()
            })
            .collect();
        assert_eq!(
            lines,
            [
                vec!["> [!secret] the key", "[secret]", "pin key"],
                vec!["> key 9876"]
            ]
        );
    }

    #[test]
    fn text_is_bounded_and_snips_long_lines() {
        let long = format!("  {}needle{}  ", "a".repeat(500), "b".repeat(500));
        let many: Vec<_> = (0..200u8)
            .map(|i| {
                note(
                    i,
                    "",
                    &format!("n{i}"),
                    &format!("needle\nneedle\nneedle\nneedle\n{long}"),
                )
            })
            .collect();
        let found = text(&notes(many), &Needle::new("needle"));
        let lines: usize = found.hits.iter().map(|h| h.lines.len()).sum();
        assert_eq!(lines, MAX_LINES);
        assert!(found.more);
        assert!(
            found
                .hits
                .iter()
                .all(|h| h.lines.len() <= MAX_LINES_PER_NOTE)
        );
        let shown = snippet(&long, 502);
        let cut = &long[shown];
        assert!(cut.starts_with('a') && cut.contains("needle"));
        assert_eq!(cut.chars().count(), SNIPPET);
        assert_eq!(&"  x  "[snippet("  x  ", 2)], "x");
        assert!(snippet("    ", 1).is_empty(), "nothing but spaces");
    }

    #[test]
    fn tags_and_tagged() {
        let n = sample();
        let shown = |needle: &str| -> Vec<String> {
            tags(&n, &Needle::new(needle))
                .iter()
                .map(|t| t.shown.as_str().to_owned())
                .collect()
        };
        assert_eq!(shown(""), ["crystal", "Home", "idea", "idea/sub", "Work"]);
        assert_eq!(shown("ID"), ["idea", "idea/sub"]);
        assert!(shown("zzz").is_empty());
        assert_eq!(tagged(&n, "#WORK"), [1, 0], "by shown name");
        assert_eq!(tagged(&n, "idea"), [2], "a parent has its children's notes");
        assert!(tagged(&n, "nope").is_empty());
    }

    /// Every filter given must match; the tag and the link narrow what
    /// the text looks at, and the results go by shown name.
    #[test]
    fn filters_combine() {
        let n = notes(vec![
            note(1, "", "hub", "[[a]] #work"),
            note(2, "", "a", "release #work/q1"),
            note(3, "", "b", "[[hub]] release #work"),
            note(4, "", "c", "release #home [[hub]]"),
            note(5, "", "d", "release #work"),
        ]);
        let found = |filter: Filter| -> Vec<(usize, usize)> {
            filtered(&n, &filter)
                .hits
                .iter()
                .map(|h| (h.note, h.lines.len()))
                .collect()
        };
        let release = Needle::new("RELEASE");
        assert!(
            found(Filter::default()).is_empty(),
            "no filter finds nothing"
        );
        assert_eq!(
            found(Filter {
                tag: Some("#work"),
                ..Filter::default()
            }),
            [(1, 0), (2, 0), (4, 0), (0, 0)],
            "by shown name, a tag below counts"
        );
        assert_eq!(
            found(Filter {
                linked: Some(0),
                ..Filter::default()
            }),
            [(1, 0), (2, 0), (3, 0)],
            "both ways, the note itself left out"
        );
        assert_eq!(
            found(Filter {
                text: Some(&release),
                tag: Some("work"),
                linked: Some(0),
            }),
            [(1, 1), (2, 1)]
        );
        assert_eq!(
            found(Filter {
                text: Some(&release),
                ..Filter::default()
            }),
            [(1, 1), (2, 1), (3, 1), (4, 1)],
            "text alone, by shown name"
        );
        assert_eq!(
            found(Filter {
                text: Some(&Needle::new("")),
                tag: Some("home"),
                ..Filter::default()
            }),
            [(3, 0)],
            "an empty needle filters nothing"
        );
        assert!(
            found(Filter {
                tag: Some("nope"),
                linked: Some(0),
                ..Filter::default()
            })
            .is_empty()
        );
        assert!(
            found(Filter {
                linked: Some(99),
                ..Filter::default()
            })
            .is_empty(),
            "a note past the end links nowhere"
        );
    }

    #[test]
    fn names_and_links_both_ways() {
        let n = notes(vec![
            note(1, "", "hub", "[[a]] [b](b.md) [[a]] [[gone]] [[hub]]"),
            note(2, "", "a", "[[hub]]"),
            note(3, "", "b", ""),
            note(4, "x", "c", "[back](../hub.md)"),
            note(5, "", "todo.txt", "[[hub]]"),
        ]);
        assert_eq!(
            linked(&n, 0),
            Linked {
                to: vec![1, 2],
                from: vec![1, 3]
            },
            "Markdown links count, a text note has none, once each"
        );
        assert_eq!(names(&n, &Needle::new("X/")), [3]);
        assert_eq!(names(&n, &Needle::new("")).len(), 5);
        assert!(names(&n, &Needle::new("txt")).is_empty());
        assert_eq!(note_named(&n, "todo"), Found::One(4));
        assert_eq!(note_named(&n, "TODO.txt"), Found::One(4));
        assert_eq!(note_named(&n, "nope"), Found::None);
    }
}
