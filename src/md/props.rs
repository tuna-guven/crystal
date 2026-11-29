//! A note's properties: the small part of YAML Obsidian's frontmatter
//! uses, read by hand rather than with a YAML crate (decision 0080).
//! `key: value`, `key: [a, b]`, and `key:` followed by `- a` lines; a
//! value in matching quotes loses them. Anything else (nested maps,
//! block scalars, comments) is a line Crystal does not read, shown as
//! written. Everything is a range into the frontmatter; nothing is
//! copied. As in Obsidian, a `tags` (or `tag`) property holds tags, and a
//! value that is one `[[link]]` is a link (`tags`, `links`).

use std::ops::Range;

use pulldown_cmark::{Event, LinkType, Parser, Tag};

use super::OPTIONS;
use crate::ui::grid::display_width;

/// A property value that is one `[[link]]`: where its target is (as
/// written, `name#fragment`) and the text it shows (the name, or the
/// text after `|`).
#[derive(Clone, PartialEq, Eq)]
pub struct PropLink {
    pub target: Range<usize>,
    pub shown: Range<usize>,
}

/// The value at `value` in `text`, if it is exactly one `[[link]]`, read
/// by the same parser as the note's other links.
pub fn link(text: &str, value: Range<usize>) -> Option<PropLink> {
    let v = &text[value.clone()];
    let mut target = None;
    let mut shown: Option<Range<usize>> = None;
    for (event, r) in Parser::new_ext(v, OPTIONS).into_offset_iter() {
        match event {
            Event::Start(Tag::Link {
                link_type: LinkType::WikiLink { .. },
                dest_url,
                ..
            }) if r == (0..v.len()) && target.is_none() => {
                // Only a target written exactly as parsed is one.
                let start = 2;
                v[start..].starts_with(&*dest_url).then_some(())?;
                target = Some(start..start + dest_url.len());
            }
            Event::Start(Tag::Paragraph) | Event::End(_) => {}
            Event::Text(_) if target.is_some() => {
                shown = Some(shown.map_or(r.clone(), |s| s.start..r.end));
            }
            _ => return None,
        }
    }
    let at = |r: Range<usize>| value.start + r.start..value.start + r.end;
    Some(PropLink {
        target: at(target.filter(|t| !t.is_empty())?),
        shown: at(shown?),
    })
}

/// Every `[[link]]` value of every property in `text`, a frontmatter's
/// inner lines.
pub fn links(text: &str) -> Vec<PropLink> {
    props(text)
        .into_iter()
        .flat_map(|p| match p {
            Prop::Field { values, .. } => values,
            Prop::Raw(_) => Vec::new(),
        })
        .filter_map(|v| link(text, v))
        .collect()
}

/// The tags of the `tags` (or `tag`) properties in `text`, a
/// frontmatter's inner lines: each value split at commas and blanks, a
/// leading `#` dropped, kept only if it is a tag the note's text could
/// hold (letters, digits, `_`, `-`, `/`, not only digits).
pub fn tags(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    for prop in props(text) {
        let Prop::Field { key, values } = prop else {
            continue;
        };
        let key = &text[key];
        if !(key.eq_ignore_ascii_case("tags") || key.eq_ignore_ascii_case("tag")) {
            continue;
        }
        for value in values {
            let mut at = value.start;
            for piece in text[value.clone()].split([',', ' ', '\t']) {
                let start = at + usize::from(piece.starts_with('#'));
                at += piece.len() + 1;
                let tag = piece
                    .strip_prefix('#')
                    .unwrap_or(piece)
                    .trim_end_matches('/');
                let valid = !tag.is_empty()
                    && !tag.chars().all(|c| c.is_ascii_digit())
                    && tag
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '/'));
                if valid {
                    out.push(start..start + tag.len());
                }
            }
        }
    }
    out
}

/// One line, or one list, of the frontmatter. No Debug: it points into
/// note text, and the ranges alone say nothing.
#[derive(Clone, PartialEq, Eq)]
pub enum Prop {
    /// A key and its values, each without quotes; no values for `key:`
    /// with nothing after it.
    Field {
        key: Range<usize>,
        values: Vec<Range<usize>>,
    },
    /// A line Crystal does not read, without its line break.
    Raw(Range<usize>),
}

/// What a part of a frontmatter line is (MD4): a key, a value (one that
/// is a `[[link]]` is drawn as a link, `link`), a list's separator, or a
/// line Crystal does not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Key,
    Value,
    Sep,
    Raw,
}

/// One line of a frontmatter as the viewer draws its row and live mode
/// its line, so both draw the same (MD4). Only the parts are drawn, in
/// order: what lies between them (`: `, quotes, brackets, an item's
/// `- `) is not; a key is padded to the values' column (`widest`). No
/// Debug: it points into note text.
#[derive(Clone, PartialEq, Eq)]
pub struct Row {
    /// The line, without its line break.
    pub line: Range<usize>,
    /// A list item (`- a` under `key:`): drawn at the values' column.
    pub item: bool,
    /// Its parts, in order; none on a blank line.
    pub parts: Vec<(Part, Range<usize>)>,
}

/// The longest key the values' column makes room for, in columns.
pub const KEY_MAX: usize = 24;

/// The widest key of `rows`, at most `KEY_MAX`: the values' column is 2
/// past it.
pub fn widest(text: &str, rows: &[Row]) -> usize {
    rows.iter()
        .flat_map(|row| &row.parts)
        .filter(|(part, _)| *part == Part::Key)
        .map(|(_, key)| display_width(&text[key.clone()]))
        .max()
        .unwrap_or(0)
        .min(KEY_MAX)
}

/// Every line of `text`, a frontmatter's inner lines, as drawn.
pub fn rows(text: &str) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::new();
    // A `key:` with nothing after it takes the `- a` lines that follow.
    let mut list_open = false;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let line = line.trim_end_matches(['\r', '\n']);
        let end = start + line.len();
        let mut row = Row {
            line: start..end,
            item: false,
            parts: Vec::new(),
        };
        if line.trim().is_empty() {
            out.push(row);
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let rest = &line[indent..];
        if let Some(item) = rest
            .strip_prefix('-')
            .filter(|r| r.is_empty() || r.starts_with(' '))
            && list_open
        {
            row.item = true;
            let from = end - item.len();
            row.parts
                .extend(value(text, from..end).map(|v| (Part::Value, v)));
            out.push(row);
            continue;
        }
        list_open = false;
        match field(text, start..end, indent) {
            Some((key, values, open)) => {
                list_open = open;
                row.parts.push((Part::Key, key));
                let mut last: Option<usize> = None;
                for v in values {
                    // Between two values of `[a, "b"]`: from the comma
                    // to the next value, its opening quote left out.
                    if let Some(prev) = last
                        && let Some(comma) = text[prev..v.start].find(',')
                    {
                        let quoted =
                            v.start > prev + comma + 1 && text[..v.start].ends_with(['"', '\'']);
                        let sep = prev + comma..v.start - usize::from(quoted);
                        row.parts.push((Part::Sep, sep));
                    }
                    last = Some(v.end);
                    row.parts.push((Part::Value, v));
                }
            }
            None => row.parts.push((Part::Raw, start..end)),
        }
        out.push(row);
    }
    out
}

/// The properties in `text`, a frontmatter's inner lines; blank lines
/// are left out.
pub fn props(text: &str) -> Vec<Prop> {
    let mut out = Vec::new();
    for row in rows(text) {
        let values = || {
            row.parts
                .iter()
                .filter(|(part, _)| *part == Part::Value)
                .map(|(_, v)| v.clone())
        };
        if row.item {
            if let Some(Prop::Field { values: list, .. }) = out.last_mut() {
                list.extend(values());
            }
            continue;
        }
        match row.parts.first() {
            Some((Part::Key, key)) => out.push(Prop::Field {
                key: key.clone(),
                values: values().collect(),
            }),
            Some((_, line)) => out.push(Prop::Raw(line.clone())),
            None => {}
        }
    }
    out
}

/// A `key: value` line: its key, its values, and whether a list may
/// follow. `None` for a line that is not one.
fn field(
    text: &str,
    line: Range<usize>,
    indent: usize,
) -> Option<(Range<usize>, Vec<Range<usize>>, bool)> {
    let s = &text[line.clone()];
    let first = s.chars().next()?;
    if indent > 0 || matches!(first, '#' | '-' | '[' | '{' | '"' | '\'') {
        return None;
    }
    let colon = s.find(':')?;
    let after = &s[colon + 1..];
    if !(after.is_empty() || after.starts_with([' ', '\t'])) {
        return None;
    }
    let key = trimmed(text, line.start..line.start + colon)?;
    let from = line.start + colon + 1;
    let Some(rest) = trimmed(text, from..line.end) else {
        return Some((key, Vec::new(), true));
    };
    let v = &text[rest.clone()];
    if v.starts_with(['|', '>', '{', '&', '*', '!']) {
        return None;
    }
    if let Some(inner) = v.strip_prefix('[') {
        let inner = inner.strip_suffix(']')?;
        let start = rest.start + 1;
        return Some((key, list(text, start..start + inner.len())?, false));
    }
    Some((key, value(text, rest).into_iter().collect(), false))
}

/// The items of `[a, "b, c", d]` between the brackets; `None` if a quote
/// is left open or an item holds a bracket.
fn list(text: &str, inner: Range<usize>) -> Option<Vec<Range<usize>>> {
    let mut items = Vec::new();
    let mut quote = None;
    let mut from = inner.start;
    for (i, c) in text[inner.clone()].char_indices() {
        let at = inner.start + i;
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '[' | ']' | '{' | '}') => return None,
            (None, ',') => {
                items.extend(value(text, from..at));
                from = at + 1;
            }
            _ => {}
        }
    }
    if quote.is_some() {
        return None;
    }
    items.extend(value(text, from..inner.end));
    Some(items)
}

/// A value: trimmed, and without matching quotes around it; `None` if
/// nothing is left.
fn value(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    let r = trimmed(text, range)?;
    let v = &text[r.clone()];
    let quoted = v.len() >= 2
        && ((v.starts_with('"') && v.ends_with('"')) || (v.starts_with('\'') && v.ends_with('\'')));
    let r = if quoted { r.start + 1..r.end - 1 } else { r };
    (!r.is_empty()).then_some(r)
}

/// `range` without its leading and trailing blanks; `None` if empty.
fn trimmed(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    let s = &text[range.clone()];
    let start = range.start + (s.len() - s.trim_start().len());
    let end = range.start + s.trim_end().len();
    (start < end).then_some(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Each property as text: `key=a|b` or `raw:line`.
    fn read(text: &str) -> Vec<String> {
        props(text)
            .into_iter()
            .map(|p| match p {
                Prop::Field { key, values } => {
                    let values: Vec<&str> = values.into_iter().map(|v| &text[v]).collect();
                    format!("{}={}", &text[key], values.join("|"))
                }
                Prop::Raw(r) => format!("raw:{}", &text[r]),
            })
            .collect()
    }

    #[test]
    fn reads_obsidian_properties() {
        let text = "title: A plan\ntags: [work, \"a, b\", 'x']\naliases:\n  - one\n  - \"two\"\ncreated: 2026-11-01\nempty:\n\ndone: true\r\n";
        assert_eq!(
            read(text),
            [
                "title=A plan",
                "tags=work|a, b|x",
                "aliases=one|two",
                "created=2026-11-01",
                "empty=",
                "done=true",
            ]
        );
    }

    /// What Crystal does not read stays as written, and a stray `- a`
    /// after a value is no list item.
    #[test]
    fn other_yaml_stays_as_written() {
        let text =
            "# note\nmap:\n  inner: 1\ntext: |\nurl:https://x\n[a]: b\nk: [open\nk: v\n- stray\n";
        assert_eq!(
            read(text),
            [
                "raw:# note",
                "map=",
                "raw:  inner: 1",
                "raw:text: |",
                "raw:url:https://x",
                "raw:[a]: b",
                "raw:k: [open",
                "k=v",
                "raw:- stray",
            ]
        );
    }

    /// A value is a link only if it is exactly one `[[link]]`.
    #[test]
    fn link_values() {
        let read =
            |v: &str| link(v, 0..v.len()).map(|l| (v[l.target].to_owned(), v[l.shown].to_owned()));
        assert_eq!(read("[[Plan]]"), Some(("Plan".into(), "Plan".into())));
        assert_eq!(
            read("[[Plan#H|the plan]]"),
            Some(("Plan#H".into(), "the plan".into()))
        );
        for v in [
            "see [[x]]",
            "[[a]] [[b]]",
            "[[]]",
            "[x](y)",
            "[[a]]!",
            "`[[a]]`",
            "plain",
        ] {
            assert!(read(v).is_none(), "{v:?}");
        }
        let text = "a: x\nb: \"[[n]]\"\nc: [\"[[m|M]]\", y]\n";
        let found: Vec<&str> = links(text).into_iter().map(|l| &text[l.shown]).collect();
        assert_eq!(found, ["n", "M"]);
    }

    /// Tags from `tags` and `tag`, any case: split at commas and blanks,
    /// `#` dropped; numbers and other characters are no tags.
    #[test]
    fn tag_values() {
        let text = "tags: [a, '#b', 12, x y, c/]\ntag: d, e\nTags:\n  - f\n  - g.h\nother: z\n";
        let found: Vec<&str> = tags(text).into_iter().map(|t| &text[t]).collect();
        assert_eq!(found, ["a", "b", "x", "y", "c", "d", "e", "f"]);
    }

    proptest! {
        /// Every range is on character boundaries, inside the text, and
        /// never holds a line break; keys and values are never empty.
        #[test]
        fn ranges_are_valid(text in "[a-c :,\\-\\[\\]\"'#|\n\r\t é]{0,60}") {
            for p in props(&text) {
                let ranges = match p {
                    Prop::Field { key, values } => {
                        prop_assert!(!key.is_empty());
                        std::iter::once(key).chain(values).collect::<Vec<_>>()
                    }
                    Prop::Raw(r) => vec![r],
                };
                for r in ranges {
                    let s = text.get(r.clone());
                    prop_assert!(s.is_some());
                    prop_assert!(!s.unwrap().contains('\n'));
                    prop_assert!(!r.is_empty());
                }
            }
        }
    }
}
