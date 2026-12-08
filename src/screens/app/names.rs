//! Names built for the session: a note's full name, note text in
//! zeroizing memory, and the shown names and tags the shell completes
//! (decision 0038: a text note's name without `.txt`).

use zeroize::Zeroizing;

use crate::md::render::shown;
use crate::notes::index::Notes;
use crate::notes::model::NoteText;
use crate::screens::shell::complete::Names;

/// `parts` as one line, built at its final size.
pub(super) fn joined(parts: &[&str]) -> Zeroizing<String> {
    let mut line = Zeroizing::new(String::with_capacity(parts.iter().map(|p| p.len()).sum()));
    for part in parts {
        line.push_str(part);
    }
    line
}

/// Note text, copied straight into zeroizing memory.
pub(super) fn text(s: &str) -> NoteText {
    NoteText::from_zeroizing(Zeroizing::new(s.to_owned()))
}

/// `folder/title`, or `title` at the top level, built at its final size.
pub(super) fn full_name(folder: &str, title: &str) -> Zeroizing<String> {
    let mut name = Zeroizing::new(String::with_capacity(folder.len() + 1 + title.len()));
    if !folder.is_empty() {
        name.push_str(folder);
        name.push('/');
    }
    name.push_str(title);
    name
}

/// Every note's shown name (a text note's without its `.txt`, decision
/// 0038) and every tag with its `#`, for the shell's completion.
pub fn names(notes: &Notes) -> Names {
    let all = notes.tags();
    let tags = all.iter().map(|tag| {
        let mut shown = Zeroizing::new(String::with_capacity(tag.shown.len() + 1));
        shown.push('#');
        shown.push_str(&tag.shown);
        shown
    });
    Names {
        notes: (0..notes.len())
            .map(|i| Zeroizing::new(shown(notes.name(i)).0.to_owned()))
            .collect(),
        tags: tags.collect(),
    }
}
