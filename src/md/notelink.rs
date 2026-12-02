//! Markdown links to notes (LK1, decision 0082): which link destinations
//! name a note, as Obsidian reads them, and what they name.
//!
//! A destination names a note when it is not empty, does not start with
//! `//` and has no scheme (`https:`, `mailto:`, any `letters:` before the
//! first `/`, `#` or `?`): `plan.md`, `work/My%20plan.md#Goals`, `plan`
//! (`.md` optional, as in Obsidian), `#Goals` (the same note). Obsidian
//! percent-encodes it (a blank as `%20`): each `%XX` is decoded, a `%`
//! without two hex digits stays as written, and a destination that does
//! not decode to UTF-8 names nothing. The angle-bracket form,
//! `<my plan.md>`, comes from the parser without its brackets.
//!
//! The result is a target as a `[[link]]` holds it, `path#fragment`, in
//! zeroizing memory; nothing here knows the notes. A path whose last part
//! ends in another extension (`pic.png`, `report.pdf`, a text note's
//! `todo.txt`) is marked `file`: Crystal has no attachments, so the index
//! counts such a link only when a note has that name (LK2).

use zeroize::Zeroizing;

/// A link destination that names a note. No Debug: it holds note text.
pub struct NoteLink {
    /// `path#fragment` decoded, as a `[[link]]`'s target is written; the
    /// path is empty for a link into the same note.
    pub target: Zeroizing<String>,
    /// Its path ends in an extension other than `.md`.
    pub file: bool,
}

/// What the link destination `dest`, as the parser gives it, names, if a
/// note.
pub fn note_link(dest: &str) -> Option<NoteLink> {
    if dest.is_empty() || dest.starts_with("//") || has_scheme(dest) {
        return None;
    }
    let target = decoded(dest)?;
    let (path, fragment) = match target.split_once('#') {
        Some((path, fragment)) => (path, Some(fragment)),
        None => (target.as_str(), None),
    };
    if path.is_empty() && fragment.is_none_or(str::is_empty) {
        return None;
    }
    let last = path.rsplit('/').next().unwrap_or(path);
    let file = last.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty()
            && (1..=8).contains(&ext.len())
            && ext.bytes().all(|b| b.is_ascii_alphanumeric())
            && !ext.eq_ignore_ascii_case("md")
    });
    Some(NoteLink { target, file })
}

/// A URI scheme first: a letter, then letters, digits, `+`, `-` or `.`,
/// then `:`, before any `/`, `#` or `?`.
fn has_scheme(dest: &str) -> bool {
    let end = dest.find([':', '/', '#', '?']);
    match end {
        Some(i) if dest.as_bytes().get(i) == Some(&b':') => {
            let scheme = &dest[..i];
            scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        }
        _ => false,
    }
}

/// `dest` with each `%XX` decoded, into zeroizing memory; `None` if the
/// result is not UTF-8.
#[expect(
    clippy::indexing_slicing,
    reason = "at < bytes.len() by the loop condition"
)]
fn decoded(dest: &str) -> Option<Zeroizing<String>> {
    let bytes = dest.as_bytes();
    let mut out = Zeroizing::new(Vec::with_capacity(bytes.len()));
    let mut at = 0;
    while at < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        let escape = match (bytes.get(at + 1), bytes.get(at + 2)) {
            (Some(&h), Some(&l)) if bytes[at] == b'%' => hex(h).zip(hex(l)),
            _ => None,
        };
        match escape {
            Some((h, l)) => {
                // Two hex digits: at most 0xFF.
                out.push(u8::try_from(h * 16 + l).unwrap_or(0));
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    // Checked first, so the bytes move into the string without a copy.
    std::str::from_utf8(&out).ok()?;
    let bytes = std::mem::take(&mut *out);
    String::from_utf8(bytes).ok().map(Zeroizing::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(dest: &str) -> Option<(String, bool)> {
        note_link(dest).map(|l| (l.target.as_str().to_owned(), l.file))
    }

    /// Obsidian's forms: percent-encoded, `.md` optional, folders from
    /// the vault's top, a heading or block after `#`, the same note.
    #[test]
    fn notes_as_obsidian_links_them() {
        for (dest, want, file) in [
            ("Three%20laws%20of%20motion", "Three laws of motion", false),
            (
                "Three%20laws%20of%20motion.md",
                "Three laws of motion.md",
                false,
            ),
            (
                "Projects/Three%20laws%20of%20motion.md",
                "Projects/Three laws of motion.md",
                false,
            ),
            ("plan.md#Goals%20now", "plan.md#Goals now", false),
            ("plan#^b1", "plan#^b1", false),
            ("#Goals", "#Goals", false),
            ("my plan.md", "my plan.md", false),
            ("100%25.md", "100%.md", false),
            ("a%2", "a%2", false),
            ("%C3%A9t%C3%A9", "été", false),
            ("../up/plan.md", "../up/plan.md", false),
            ("pic.png", "pic.png", true),
            ("todo.txt", "todo.txt", true),
            ("v1.2%20notes", "v1.2 notes", false),
            ("Note.MD", "Note.MD", false),
        ] {
            assert_eq!(named(dest), Some((want.to_owned(), file)), "{dest}");
        }
        for dest in [
            "",
            "#",
            "https://a.org",
            "HTTP://a.org",
            "mailto:me@a.org",
            "file:///etc/passwd",
            "x-app:open",
            "//host/plan.md",
            "%FF.md",
            "%C3",
        ] {
            assert!(note_link(dest).is_none(), "{dest:?}");
        }
        // A colon after a slash or `#` is no scheme.
        assert!(note_link("notes/a:b.md").is_some() && note_link("#a:b").is_some());
    }

    proptest::proptest! {
        /// Decoding never panics, and every byte written as `%XX` comes
        /// back as itself.
        #[test]
        fn escapes_round_trip(name in "[a-z é/.%#:]{0,20}") {
            let _ = note_link(&name);
            let encoded: String = name.bytes().map(|b| format!("%{b:02X}")).collect();
            if let Some(link) = note_link(&encoded) {
                proptest::prop_assert_eq!(link.target.as_str(), name.as_str());
            }
        }
    }
}
