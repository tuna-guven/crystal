//! Where a block from the menu goes (decision 0085): on the cursor's
//! line if it is empty, else on a new line after it, always with a blank
//! line between the block and a line with text above or below it, so
//! the block is never read as part of a paragraph (a `---` under text
//! would make it a heading). Nothing in the text changes: the block, and
//! at most a blank line before and after it, are inserted at one offset.
//!
//! A line with only spaces counts as a line with text: it is kept
//! whole. Pure, on offsets and fixed text.

/// Where to insert, what goes around the block, and where the cursor
/// lands: insert `before`, the block's text and `after` at `at`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
    /// A char boundary of the text: a line's start or end.
    pub at: usize,
    pub before: &'static str,
    pub after: &'static str,
    /// In the text after the insertion.
    pub cursor: usize,
}

impl Placed {
    /// How many bytes go in with a block `block_len` bytes long.
    pub fn len(&self, block_len: usize) -> usize {
        self.before.len() + block_len + self.after.len()
    }
}

/// Where a block goes in `text` for a cursor at `cursor` (clamped to the
/// text; any byte works, as only line breaks are looked for): fixed text
/// or a table made from its size (`menu::table`), the cursor `in_block`
/// bytes into it.
pub fn place(text: &str, cursor: usize, in_block: usize) -> Placed {
    let bytes = text.as_bytes();
    let cursor = cursor.min(bytes.len());
    let start = bytes[..cursor]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |i| i + 1);
    let end = bytes[cursor..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(bytes.len(), |i| cursor + i);
    let empty = start == end;
    let at = if empty { start } else { end };
    // On an empty line: a blank line first only if the line above has
    // text (`start - 1` is its line break). Below a line with text: its
    // line break, then a blank line.
    let before = if !empty {
        "\n\n"
    } else if start >= 2 && bytes[start - 2] != b'\n' {
        "\n"
    } else {
        ""
    };
    // `at` is a line's end: its line break, if any, then the next line.
    let next_has_text = at + 1 < bytes.len() && bytes[at + 1] != b'\n';
    let after = if next_has_text { "\n" } else { "" };
    Placed {
        at,
        before,
        after,
        cursor: at + before.len() + in_block,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Block, Entry, GRID, Kind, MAIN, table};
    use super::*;
    use proptest::prelude::*;

    const H2: Block = Block {
        text: "## ",
        cursor: 3,
    };

    /// The text after inserting `block` as `place` says.
    fn inserted(text: &str, cursor: usize, block: Block) -> (String, usize) {
        let p = place(text, cursor, block.cursor);
        let out = format!(
            "{}{}{}{}{}",
            &text[..p.at],
            p.before,
            block.text,
            p.after,
            &text[p.at..]
        );
        assert_eq!(out.len(), text.len() + p.len(block.text.len()));
        (out, p.cursor)
    }

    /// Every fixed block, and tables made in each size of the grid's
    /// corners and middle (leaked: tests only, a few bytes each).
    fn blocks() -> Vec<Block> {
        let mut all = Vec::new();
        for (columns, rows) in [(1, 1), (3, 2), (GRID, 1), (1, GRID), (GRID, GRID)] {
            let (text, cursor) = table(columns, rows);
            all.push(Block {
                text: text.leak(),
                cursor,
            });
        }
        let mut add = |entries: &[Entry]| {
            for entry in entries {
                if let Kind::Block(block) = entry.kind {
                    all.push(block);
                }
            }
        };
        add(&MAIN);
        for entry in &MAIN {
            if let Kind::Sub(entries) = entry.kind {
                add(entries);
            }
        }
        all
    }

    #[test]
    fn on_an_empty_line_or_below_a_line_with_text() {
        // `|` marks the cursor in the result.
        let cases = [
            ("", 0, "## |"),
            ("a\n\n\nb", 2, "a\n\n## |\n\nb"),
            ("a\n\nb", 2, "a\n\n## |\n\nb"),
            ("a\n", 2, "a\n\n## |"),
            ("\nb", 0, "## |\n\nb"),
            ("a", 0, "a\n\n## |"),
            ("a", 1, "a\n\n## |"),
            ("ab\ncd", 1, "ab\n\n## |\n\ncd"),
            ("ab\n\ncd", 1, "ab\n\n## |\n\ncd"),
            ("ab\ncd", 4, "ab\ncd\n\n## |"),
            ("  \nb", 1, "  \n\n## |\n\nb"),
        ];
        for (text, cursor, want) in cases {
            let (out, at) = inserted(text, cursor, H2);
            let mut shown = out.clone();
            shown.insert(at, '|');
            assert_eq!(shown, want, "{text:?} at {cursor}");
        }
    }

    /// Each block, with an `x` typed at its cursor (but the divider,
    /// whose cursor is at its end), parses as what it is, and the
    /// paragraphs around it stay whole: `para` and `end` never take it in.
    #[test]
    fn blocks_parse_as_blocks() {
        use pulldown_cmark::{Event, Tag, TagEnd};
        for block in blocks() {
            for (text, cursor) in [("para\n\nend", 5), ("para\nend", 1), ("para\n", 5)] {
                let (mut out, at) = inserted(text, cursor, block);
                if block.text != "---" {
                    out.insert(at, 'x');
                }
                let events: Vec<Event<'_>> = crate::md::events(&out).map(|(e, _)| e).collect();
                let found = events.iter().any(|e| match block.text {
                    t if t.starts_with('|') => matches!(e, Event::Start(Tag::Table(_))),
                    t if t.starts_with("```") => matches!(e, Event::Start(Tag::CodeBlock(_))),
                    t if t.starts_with('>') => matches!(e, Event::Start(Tag::BlockQuote(_))),
                    t if t.starts_with('#') => matches!(e, Event::Start(Tag::Heading { .. })),
                    "---" => matches!(e, Event::Rule),
                    t if t.starts_with('$') => matches!(e, Event::DisplayMath(_)),
                    _ => matches!(e, Event::Start(Tag::List(_))),
                });
                assert!(found, "{out:?}: {events:?}");
                for (word, i) in [("para", 1), ("end", usize::MAX)] {
                    let Some(at) = events
                        .iter()
                        .position(|e| matches!(e, Event::Text(t) if t.as_ref() == word))
                    else {
                        continue;
                    };
                    let whole = if i == 1 {
                        events.get(at + 1) == Some(&Event::End(TagEnd::Paragraph))
                    } else {
                        at > 0 && events[at - 1] == Event::Start(Tag::Paragraph)
                    };
                    assert!(whole, "{word} in {out:?}: {events:?}");
                }
            }
        }
    }

    proptest! {
        /// Any text, any cursor, any block: the text before and after the
        /// insertion point is unchanged; the block starts a line and has
        /// a blank line (or the text's edge) above and below it; the
        /// cursor lands in the block on a char boundary.
        #[test]
        fn only_inserts_and_keeps_blank_lines(
            text in "[a \n\u{e9}]{0,40}",
            cursor in any::<prop::sample::Index>(),
            which in any::<prop::sample::Index>(),
        ) {
            let all = blocks();
            let block = all[which.index(all.len())];
            let cursor = cursor.index(text.len() + 1);
            let p = place(&text, cursor, block.cursor);
            prop_assert!(text.is_char_boundary(p.at));
            let (out, at) = inserted(&text, cursor, block);
            prop_assert!(out.starts_with(&text[..p.at]));
            prop_assert!(out.ends_with(&text[p.at..]));
            let first = p.at + p.before.len();
            let last = first + block.text.len();
            prop_assert_eq!(&out[first..last], block.text);
            prop_assert!(first == 0 || out[..first].ends_with('\n'));
            prop_assert!(first <= 1 || out[..first].ends_with("\n\n"));
            let rest = &out[last..];
            prop_assert!(rest.is_empty() || rest.starts_with('\n'));
            prop_assert!(rest.len() <= 1 || rest.starts_with("\n\n"));
            prop_assert!((first..=last).contains(&at) && out.is_char_boundary(at));
            prop_assert_eq!(at, first + block.cursor);
        }
    }
}
