//! Finding notes by name (decision 0034): a full `folder/title`, a bare
//! title when exactly one note has it, a Markdown link's relative path
//! (LK2), each case-insensitive, and each also as it will answer after a
//! rename that is not saved yet (`Moved`), so `relink` can check links
//! against the names they will have.

use zeroize::Zeroizing;

use super::*;
use crate::notes::model::name::{NameKey, unique_key};

/// A rename not yet saved, for `find_as`: `note` will have the full name
/// `name` and the title `title` (both as `unique_key`s), in `folder`. No
/// Debug: the keys are note names.
pub(super) struct Moved<'a> {
    pub(super) note: usize,
    pub(super) name: NameKey,
    pub(super) title: NameKey,
    pub(super) folder: &'a str,
    /// The new title, as written.
    pub(super) shown: &'a str,
}

impl Notes {
    /// A full name (any case), else a bare title that one note has. As in
    /// Obsidian, `name.md` also finds the note `name` (a note really
    /// titled `name.md` comes first).
    pub fn find(&self, name: &str) -> Found {
        self.find_as(name, None)
    }

    /// `find`, or with `after`, what `find` will answer once that move is
    /// saved: one set of rules for both, so `relinked` cannot disagree
    /// with the resolver.
    pub(super) fn find_as(&self, name: &str, after: Option<&Moved<'_>>) -> Found {
        match self.find_exact(name, after) {
            Found::None => name
                .len()
                .checked_sub(3)
                .filter(|&at| name.is_char_boundary(at) && name[at..].eq_ignore_ascii_case(".md"))
                .map_or(Found::None, |at| self.find_exact(&name[..at], after)),
            found => found,
        }
    }

    /// A full name, else a bare title. With `after`, the moved note is
    /// found by its new name and title only.
    fn find_exact(&self, name: &str, after: Option<&Moved<'_>>) -> Found {
        let moved = after.map(|m| m.note);
        let (folder, title) = name.rsplit_once('/').unwrap_or(("", name));
        let key = unique_key(folder, title);
        if let Some(m) = after
            && key == m.name
        {
            return Found::One(m.note);
        }
        match self.by_name.get(&key) {
            Some(&index) if Some(index) != moved => return Found::One(index),
            _ => {}
        }
        if name.contains('/') {
            return Found::None;
        }
        let key = unique_key("", name);
        let mut list: Vec<usize> = self
            .by_title
            .get(&key)
            .map(|list| list.iter().copied().filter(|&i| Some(i) != moved).collect())
            .unwrap_or_default();
        if let Some(m) = after
            && key == m.title
        {
            list.push(m.note);
        }
        match list[..] {
            [] => Found::None,
            [one] => Found::One(one),
            _ => Found::Ambiguous(list),
        }
    }

    /// The note a Markdown link's `path` names from note `from` (LK2,
    /// decision 0082). Obsidian writes three forms (its "New link
    /// format": shortest path, relative path, absolute path in vault), and
    /// each is found. First relative to `from`'s folder (a same-folder
    /// `plan.md` as the relative format writes it); then a `./` or `../`
    /// path is nothing (past the vault's top too), another path with a
    /// `/` is from the vault's top, and a bare name is a title, as a
    /// `[[link]]`'s. `.md` is optional. A path only ever names a note:
    /// nothing is opened.
    pub fn find_path(&self, from: usize, path: &str) -> Found {
        self.find_path_as(from, path, None)
    }

    /// `find_path`, or with `after`, what it will answer once that move
    /// is saved (LK5): the moved note found by its new name only, and a
    /// link in the moved note read from its new folder.
    pub(super) fn find_path_as(&self, from: usize, path: &str, after: Option<&Moved<'_>>) -> Found {
        let folder = match after {
            Some(m) if m.note == from => m.folder,
            _ => self
                .contents
                .notes
                .get(from)
                .map_or("", |n| n.folder.as_str()),
        };
        if let Some(joined) = joined(folder, path)
            && let Found::One(index) = self.find_full_as(&joined, after)
        {
            return Found::One(index);
        }
        if path.starts_with("./") || path.starts_with("../") {
            Found::None
        } else if path.contains('/') {
            self.find_full_as(path.trim_start_matches('/'), after)
        } else {
            self.find_as(path, after)
        }
    }

    /// The note with exactly this full name (any case), `.md` optional;
    /// never a bare title. With `after`, as `find_as` sees the move.
    fn find_full_as(&self, name: &str, after: Option<&Moved<'_>>) -> Found {
        let one = |name: &str| {
            let (folder, title) = name.rsplit_once('/').unwrap_or(("", name));
            let key = unique_key(folder, title);
            if let Some(m) = after
                && key == m.name
            {
                return Some(m.note);
            }
            self.by_name
                .get(&key)
                .copied()
                .filter(|&i| after.is_none_or(|m| m.note != i))
        };
        let stripped = name
            .len()
            .checked_sub(3)
            .filter(|&at| name.is_char_boundary(at) && name[at..].eq_ignore_ascii_case(".md"))
            .map(|at| &name[..at]);
        one(name)
            .or_else(|| stripped.and_then(one))
            .map_or(Found::None, Found::One)
    }
}

/// `folder` and then `path`, its `.` and `..` parts taken (LK2): the
/// full name a relative link names; `None` past the vault's top.
fn joined(folder: &str, path: &str) -> Option<Zeroizing<String>> {
    let mut parts: Vec<&str> = folder.split('/').filter(|p| !p.is_empty()).collect();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    let mut name = Zeroizing::new(String::with_capacity(folder.len() + 1 + path.len()));
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            name.push('/');
        }
        name.push_str(part);
    }
    Some(name)
}
