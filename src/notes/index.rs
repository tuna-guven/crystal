//! An unlocked vault's notes and the indexes built from them
//! (decision 0034): built at unlock, never stored,
//! all in zeroizing memory.
//!
//! - names: each note's full name (`folder/title`), and a case-insensitive
//!   lookup; a bare title resolves when exactly one note has it;
//! - tags: Obsidian `#tag` in Markdown text outside code, case-insensitive;
//! - links: each Markdown note's `[[link]]` targets (followed in the pager),
//!   and its headings and block ids (`^id`), so links to them can be
//!   checked without rendering.
//!
//! Plain text notes (`*.txt`, decision 0038) contribute names only.
//!
//! Parts, one job each: this file holds the index's types and builds it
//! (`Notes::new`, `reindex`); `scan` reads one Markdown note for it;
//! `lookup` finds notes by name; `links` follows links and lists
//! backlinks; `relink` rewrites links when a note is renamed. Every name,
//! tag and link is note text: zeroizing, and no Debug on the types that
//! hold it.

use std::collections::HashMap;

use zeroize::Zeroizing;

use crate::md::render::{Kind, kind_of};
use crate::notes::model::Note;
use crate::notes::model::name::{NameKey, unique_key};
use crate::storage::vault::codec::VaultContents;

mod links;
mod lookup;
mod relink;
mod scan;
#[cfg(test)]
pub(crate) mod tests;

use scan::{Scan, scan};

/// How many tags above a nested one it counts for (LK7): `#a/b/…/i/j`
/// counts for its first eight parents.
const MAX_TAG_PARENTS: usize = 8;

/// One tag: as first written, and the notes that have it.
pub struct TagEntry {
    pub shown: Zeroizing<String>,
    pub notes: Vec<usize>,
}

pub struct Notes {
    pub contents: VaultContents,
    /// `folder/title` per note, in note order.
    names: Vec<Zeroizing<String>>,
    by_name: HashMap<NameKey, usize>,
    /// Lowercased title to the notes that have it.
    by_title: HashMap<NameKey, Vec<usize>>,
    /// By lowercased tag; sorted by `tags()`.
    tags: HashMap<NameKey, TagEntry>,
    /// The links per note (`[[…]]` and Markdown links to notes).
    links: Vec<Vec<Link>>,
    /// Heading texts per note.
    headings: Vec<Vec<Zeroizing<String>>>,
    /// Block ids per note.
    blocks: Vec<Vec<Zeroizing<String>>>,
    /// Every note's `aliases` (LK6), in note order: offered by the `[[`
    /// suggestions, never a link target (as in Obsidian).
    aliases: Vec<Alias>,
}

/// One of a note's `aliases` (LK6): the note, the alias as written, and
/// the note's name to show dimmed after it in the suggestions. No Debug:
/// note text.
pub struct Alias {
    pub note: usize,
    pub alias: Zeroizing<String>,
    pub after: Zeroizing<String>,
}

/// How a link was written (LK2, decision 0082).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// `[[name#fragment]]`, `![[embed]]`, a property's `[[link]]`.
    Wiki,
    /// `[text](path#fragment)` or `![text](path)` naming a note
    /// (`md::notelink`); one to another file type (`pic.png`) is none, as
    /// such files are attachments in Obsidian and Crystal has none.
    Markdown,
}

/// A link as the index holds it. No Debug: it holds note text.
pub struct Link {
    /// The target, `name#fragment`, as a `[[link]]` writes it (a
    /// Markdown link's path decoded).
    pub target: Zeroizing<String>,
    pub form: Form,
}

/// Where a link points inside its note.
#[derive(Debug, PartialEq, Eq)]
pub enum Fragment<'a> {
    Heading(&'a str),
    Block(&'a str),
}

/// A link target split: the note's name (empty for the same note) and
/// what inside it.
pub fn split_target(target: &str) -> (&str, Option<Fragment<'_>>) {
    match target.split_once('#') {
        None => (target, None),
        Some((name, fragment)) => (
            name,
            Some(match fragment.strip_prefix('^') {
                Some(id) => Fragment::Block(id),
                None => Fragment::Heading(fragment),
            }),
        ),
    }
}

/// Why a link does not lead anywhere.
#[derive(Debug, PartialEq, Eq)]
pub enum Broken {
    NoNote,
    /// A bare title more than one note has.
    Ambiguous,
    NoHeading,
    NoBlock,
}

impl Broken {
    pub fn describe(&self) -> &'static str {
        match self {
            Self::NoNote => "no note with that name",
            Self::Ambiguous => "more than one note has that title; write folder/title",
            Self::NoHeading => "that note has no such heading",
            Self::NoBlock => "that note has no such block (^id)",
        }
    }
}

/// How a name given by the user resolved.
#[derive(Debug, PartialEq, Eq)]
pub enum Found {
    One(usize),
    None,
    /// A bare title that more than one note has.
    Ambiguous(Vec<usize>),
}

impl Notes {
    pub fn new(contents: VaultContents) -> Self {
        let mut notes = Self {
            names: Vec::new(),
            by_name: HashMap::new(),
            by_title: HashMap::new(),
            tags: HashMap::new(),
            links: Vec::new(),
            headings: Vec::new(),
            blocks: Vec::new(),
            aliases: Vec::new(),
            contents,
        };
        notes.reindex();
        notes
    }

    /// Builds the indexes from `contents` again, after a save changed the
    /// notes. The old entries are dropped, which wipes them.
    pub fn reindex(&mut self) {
        let count = self.contents.notes.len();
        self.names = Vec::with_capacity(count);
        self.by_name = HashMap::with_capacity(count);
        self.by_title = HashMap::with_capacity(count);
        self.tags = HashMap::new();
        self.links = Vec::with_capacity(count);
        self.headings = Vec::with_capacity(count);
        self.blocks = Vec::with_capacity(count);
        self.aliases = Vec::new();
        let notes = self;
        for index in 0..count {
            let note = &notes.contents.notes[index];
            notes.names.push(full_name(note));
            notes
                .by_name
                .insert(unique_key(note.folder.as_str(), note.title.as_str()), index);
            notes
                .by_title
                .entry(unique_key("", note.title.as_str()))
                .or_default()
                .push(index);
            let Scan {
                tags,
                links,
                headings,
                blocks,
                aliases,
            } = match kind_of(note.title.as_str()) {
                Kind::Markdown => scan(note.body.as_str()),
                Kind::Plain => Scan::default(),
            };
            notes.headings.push(headings);
            notes.blocks.push(blocks);
            for alias in aliases {
                let name = full_name(&notes.contents.notes[index]);
                let mut after = Zeroizing::new(String::with_capacity(name.len() + 2));
                after.push_str("  ");
                after.push_str(&name);
                notes.aliases.push(Alias {
                    note: index,
                    alias,
                    after,
                });
            }
            // A nested tag counts for each tag above it too (LK7):
            // `#a/b/c` for `#a/b` and `#a`, as Obsidian's search finds
            // `#a/b/c` by `tag:a`; each shown as first written. At most
            // `MAX_TAG_PARENTS` of them, so a tag of a million `/`s is no
            // million copies of itself (MD22's rule: linear in the note).
            for tag in tags {
                let ends = tag
                    .match_indices('/')
                    .map(|(i, _)| i)
                    .take(MAX_TAG_PARENTS)
                    .chain([tag.len()]);
                for end in ends {
                    let name = &tag[..end];
                    if name.is_empty() {
                        continue;
                    }
                    let entry =
                        notes
                            .tags
                            .entry(unique_key("", name))
                            .or_insert_with(|| TagEntry {
                                shown: Zeroizing::new(name.to_owned()),
                                notes: Vec::new(),
                            });
                    if entry.notes.last() != Some(&index) {
                        entry.notes.push(index);
                    }
                }
            }
            notes.links.push(links);
        }
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    /// `folder/title`, or `title` at the top level.
    pub fn name(&self, index: usize) -> &str {
        &self.names[index]
    }

    pub fn note(&self, index: usize) -> &Note {
        &self.contents.notes[index]
    }

    /// Whether a note has exactly this folder and title, ignoring case (the
    /// vault's uniqueness rule).
    pub fn exists(&self, folder: &str, title: &str) -> bool {
        self.by_name.contains_key(&unique_key(folder, title))
    }

    /// Every tag, sorted case-insensitively part by part, so a nested
    /// tag follows its parent (`a`, `a/b`, `a-x`; LK7).
    pub fn tags(&self) -> Vec<&TagEntry> {
        let mut tags: Vec<&TagEntry> = self.tags.values().collect();
        // Each part ignoring case only, compared in place (no copy of
        // the tag); the case breaks a tie last.
        tags.sort_by(|a, b| {
            let mut x = a.shown.split('/');
            let mut y = b.shown.split('/');
            loop {
                let order = match (x.next(), y.next()) {
                    (Some(p), Some(q)) => p
                        .chars()
                        .flat_map(char::to_lowercase)
                        .cmp(q.chars().flat_map(char::to_lowercase)),
                    (None, Some(_)) => std::cmp::Ordering::Less,
                    (Some(_), None) => std::cmp::Ordering::Greater,
                    (None, None) => return cmp_ci(&a.shown, &b.shown),
                };
                if order != std::cmp::Ordering::Equal {
                    return order;
                }
            }
        });
        tags
    }

    /// The notes with `tag` (with or without `#`, any case).
    pub fn tagged(&self, tag: &str) -> &[usize] {
        let tag = tag.strip_prefix('#').unwrap_or(tag);
        self.tags
            .get(&unique_key("", tag))
            .map_or(&[], |entry| entry.notes.as_slice())
    }

    /// Every note's aliases, in note order (LK6).
    pub fn aliases(&self) -> &[Alias] {
        &self.aliases
    }

    /// The headings of a note, in order, as links match them: for the
    /// editor's link suggestions (decision 0075).
    pub fn headings(&self, index: usize) -> &[Zeroizing<String>] {
        &self.headings[index]
    }
}

/// The headings of a Markdown note's text, as the index reads them, for
/// the note being edited (decision 0075); zeroizing, like the index.
pub fn headings_in(body: &str) -> Vec<Zeroizing<String>> {
    scan(body).headings
}

/// `folder/title`, built once at its final size.
fn full_name(note: &Note) -> Zeroizing<String> {
    let (folder, title) = (note.folder.as_str(), note.title.as_str());
    let mut name = Zeroizing::new(String::with_capacity(folder.len() + 1 + title.len()));
    if !folder.is_empty() {
        name.push_str(folder);
        name.push('/');
    }
    name.push_str(title);
    name
}

/// Case-insensitive ordering without making lowercase copies; text equal
/// ignoring case is then ordered by its original form, so the order is
/// stable.
pub fn cmp_ci(a: &str, b: &str) -> std::cmp::Ordering {
    a.chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase))
        .then_with(|| a.cmp(b))
}

/// `a` and `b` equal ignoring case, without lowercase copies.
fn eq_ci(a: &str, b: &str) -> bool {
    a.chars()
        .flat_map(char::to_lowercase)
        .eq(b.chars().flat_map(char::to_lowercase))
}
