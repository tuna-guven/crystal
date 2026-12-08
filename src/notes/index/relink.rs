//! Keeping links working across a rename (`mv`, LK5): every `[[link]]`
//! and Markdown link to a note that the new name would break, capture or
//! make ambiguous is rewritten in the same save, and Markdown paths are
//! percent-encoded as Obsidian writes them. Only the places the parser
//! itself reads as links are touched, never text inside code.

use std::ops::Range;

use pulldown_cmark::{Event, LinkType, Tag, TagEnd};
use zeroize::Zeroizing;

use super::lookup::Moved;
use super::*;
use crate::md::events;
use crate::md::notelink::note_link;
use crate::md::props;
use crate::md::render::{Kind, kind_of};
use crate::notes::model::name::unique_key;

impl Notes {
    /// For `mv` (decision 0034, "Renames rewrite
    /// links"): the new text of every note whose `[[links]]` must change
    /// when `moved` becomes `folder/title`, so each link leads where it did.
    /// For `new`, `moved` is `len()`, the index the new note gets: no link
    /// leads there yet, so only links the new name would capture or make
    /// ambiguous change.
    ///
    /// Every link that leads to one note now is resolved again as it will
    /// be after the move (`find_as`). If it would then lead elsewhere, or
    /// nowhere, or become ambiguous, it is rewritten: a link to `moved` to
    /// its new title, or its full name when another note has that title
    /// too; a link to another note to that note's full name. That covers a
    /// bare title the new title makes ambiguous, and a name the new one
    /// captures (`[[plan.md]]` led to `plan` by dropping `.md`, and would
    /// lead to a note renamed `plan.md`; found by review).
    ///
    /// `|shown text` and `#fragment` stay. Broken and ambiguous links,
    /// `[[#heading]]` links within a note, code and plain text notes are
    /// not touched. Nothing is changed here; the session saves the result.
    pub fn relinked(
        &self,
        moved: usize,
        folder: &str,
        title: &str,
    ) -> Vec<(usize, Zeroizing<String>)> {
        let after = Moved {
            note: moved,
            name: unique_key(folder, title),
            title: unique_key("", title),
            folder,
            shown: title,
        };
        // The notes that will share `moved`'s new title.
        let sharing: Vec<usize> = self
            .by_title
            .get(&after.title)
            .map(|list| list.iter().copied().filter(|&i| i != moved).collect())
            .unwrap_or_default();
        let moved_name = if sharing.is_empty() {
            Zeroizing::new(title.to_owned())
        } else {
            let mut name = Zeroizing::new(String::with_capacity(folder.len() + 1 + title.len()));
            if !folder.is_empty() {
                name.push_str(folder);
                name.push('/');
            }
            name.push_str(title);
            name
        };
        let mut changed = Vec::new();
        for (index, note) in self.contents.notes.iter().enumerate() {
            if kind_of(note.title.as_str()) != Kind::Markdown {
                continue;
            }
            let body = note.body.as_str();
            let mut edits: Vec<(Range<usize>, Zeroizing<String>)> = Vec::new();
            for range in link_names(body) {
                let name = &body[range.clone()];
                let Found::One(to) = self.find(name) else {
                    continue;
                };
                // Still leads there after the move: stays as written.
                if matches!(self.find_as(name, Some(&after)), Found::One(now) if now == to) {
                    continue;
                }
                let new_name = if to == moved {
                    moved_name.as_str()
                } else {
                    self.names[to].as_str()
                };
                if new_name != name {
                    edits.push((range, Zeroizing::new(new_name.to_owned())));
                }
            }
            // Markdown links to notes, by the same rule (LK5): a path that
            // will lead elsewhere, nowhere or to more than one note is
            // written again, the moved note's own relative ones too.
            for range in md_paths(body) {
                let Some(old) = note_link(&body[range.clone()]) else {
                    continue;
                };
                let path = old.target.as_str();
                let Found::One(to) = self.find_path(index, path) else {
                    continue;
                };
                if matches!(self.find_path_as(index, path, Some(&after)), Found::One(now) if now == to)
                {
                    continue;
                }
                if let Some(new) = self.new_path(index, path, to, &after) {
                    edits.push((range, new));
                }
            }
            if edits.is_empty() {
                continue;
            }
            edits.sort_by_key(|(range, _)| range.start);
            // Built at its final size, so it never reallocates.
            let len = edits
                .iter()
                .fold(body.len(), |len, (r, new)| len - r.len() + new.len());
            let mut text = Zeroizing::new(String::with_capacity(len));
            let mut at = 0;
            for (range, new_name) in edits {
                text.push_str(&body[at..range.start]);
                text.push_str(&new_name);
                at = range.end;
            }
            text.push_str(&body[at..]);
            changed.push((index, text));
        }
        changed
    }

    /// A path for a Markdown link in note `from`, written `old`, to lead to
    /// `to` again once `after` is saved (LK5), percent-encoded: of a bare
    /// title, the path from the vault's top and one relative to `from`'s
    /// folder (`./`, `../`), the first that leads there, in the form
    /// `old` was written in first (relative before the others for a
    /// relative one, the vault's path before relative for one with a
    /// `/`); `.md` kept if it was written and still leads there.
    fn new_path(
        &self,
        from: usize,
        old: &str,
        to: usize,
        after: &Moved<'_>,
    ) -> Option<Zeroizing<String>> {
        let ext = old
            .len()
            .checked_sub(3)
            .filter(|&at| old.is_char_boundary(at) && old[at..].eq_ignore_ascii_case(".md"))
            .map_or("", |at| &old[at..]);
        let place = |i: usize| -> (&str, &str) {
            if i == after.note {
                (after.folder, after.shown)
            } else {
                let n = &self.contents.notes[i];
                (n.folder.as_str(), n.title.as_str())
            }
        };
        let (to_folder, to_title) = place(to);
        let from_folder = if from == after.note {
            after.folder
        } else {
            self.contents.notes[from].folder.as_str()
        };
        let build = |parts: &[&str]| {
            let mut s = Zeroizing::new(String::with_capacity(
                parts.iter().map(|p| p.len()).sum::<usize>() + 3,
            ));
            for part in parts {
                s.push_str(part);
            }
            s.push_str(ext);
            s
        };
        let bare = build(&[to_title]);
        let slash = if to_folder.is_empty() { "" } else { "/" };
        let vault = build(&[to_folder, slash, to_title]);
        // Up from `from`'s folder to the common one, then down.
        let ours: Vec<&str> = from_folder.split('/').filter(|p| !p.is_empty()).collect();
        let theirs: Vec<&str> = to_folder.split('/').filter(|p| !p.is_empty()).collect();
        let common = ours
            .iter()
            .zip(&theirs)
            .take_while(|(a, b)| eq_ci(a, b))
            .count();
        let mut parts: Vec<&str> = Vec::new();
        if ours.len() == common {
            parts.push("./");
        }
        parts.extend(std::iter::repeat_n("../", ours.len() - common));
        for part in &theirs[common..] {
            parts.extend([*part, "/"]);
        }
        parts.push(to_title);
        let relative = build(&parts);
        let order: Vec<&Zeroizing<String>> = if old.starts_with("./") || old.starts_with("../") {
            vec![&relative]
        } else if old.contains('/') {
            vec![&vault, &relative]
        } else {
            vec![&bare, &vault, &relative]
        };
        // A `#` would start a fragment once decoded: a note named with
        // one cannot be linked (as with `[[a#b]]`), so the link stays.
        let leads = |path: &str| {
            !path.contains('#')
                && matches!(self.find_path_as(from, path, Some(after)), Found::One(t) if t == to)
        };
        // With `.md` first if it was written; else without, as `name.md`
        // may now name another note (one a `new` titled `name.md`).
        let found = order.iter().find(|p| leads(p)).map(|p| encoded(p));
        found.or_else(|| {
            order.iter().find_map(|p| {
                let bare = p.strip_suffix(ext).filter(|_| !ext.is_empty())?;
                leads(bare).then(|| encoded(bare))
            })
        })
    }
}

/// Where the path of each Markdown link naming a note in `body` is
/// written (LK5): its destination up to a `#`, percent-encoded as written;
/// found only where it is written as the parser read it (no escapes), as
/// for `[[links]]`, and never empty (a link into the same note moves with
/// it). A reference link's definition elsewhere is not rewritten.
fn md_paths(body: &str) -> Vec<Range<usize>> {
    // Each open link: whether it names a note, its destination, and where
    // its text ends so far. The destination is written right after the
    // text, `](` (and `<`) between: found there, not by a search, so a
    // title holding `](` is never taken for it, and the scan is one pass
    // (LK9).
    struct Open<'a> {
        named: bool,
        dest: pulldown_cmark::CowStr<'a>,
        text_end: usize,
    }
    let mut paths = Vec::new();
    let mut open: Vec<Open<'_>> = Vec::new();
    for (event, range) in events(body) {
        match event {
            Event::Start(
                Tag::Link {
                    link_type,
                    dest_url,
                    ..
                }
                | Tag::Image {
                    link_type,
                    dest_url,
                    ..
                },
            ) => {
                let image = body[range.clone()].starts_with('!');
                let named = !matches!(
                    link_type,
                    LinkType::WikiLink { .. } | LinkType::Autolink | LinkType::Email
                ) && note_link(&dest_url).is_some_and(|l| !l.file);
                open.push(Open {
                    named,
                    dest: dest_url,
                    text_end: range.start + 1 + usize::from(image),
                });
            }
            Event::End(TagEnd::Link | TagEnd::Image) => {
                let Some(link) = open.pop() else {
                    continue;
                };
                if let Some(parent) = open.last_mut() {
                    parent.text_end = parent.text_end.max(range.end);
                }
                if !link.named {
                    continue;
                }
                let after = body.get(link.text_end..).unwrap_or("");
                let Some(rest) = after.strip_prefix("](") else {
                    continue;
                };
                let angle = usize::from(rest.starts_with('<'));
                if !rest[angle..].starts_with(&*link.dest) {
                    continue;
                }
                let path = link.dest.split('#').next().unwrap_or("");
                if !path.is_empty() {
                    let start = link.text_end + 2 + angle;
                    paths.push(start..start + path.len());
                }
            }
            _ => {
                if let Some(top) = open.last_mut() {
                    top.text_end = top.text_end.max(range.end);
                }
            }
        }
    }
    paths
}

/// `path` percent-encoded where a Markdown link's destination needs it
/// (LK5): a blank as `%20`, as Obsidian writes it, and every character
/// that would end or change the link (`%`, brackets, `#`, `?`, `\`, `|`,
/// `^`, a backquote, a quote, control characters); other characters,
/// `/` and letters beyond ASCII among them, stay.
fn encoded(path: &str) -> Zeroizing<String> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = Zeroizing::new(String::with_capacity(path.len() * 3));
    for c in path.chars() {
        let escape = c.is_ascii_control() || " %()<>[]#?\\|^`\"".contains(c);
        if escape {
            // ASCII: one byte.
            let b = c as u8;
            out.push('%');
            out.push(char::from(HEX[usize::from(b >> 4)]));
            out.push(char::from(HEX[usize::from(b & 15)]));
        } else {
            out.push(c);
        }
    }
    out
}

/// Where the note name of each `[[link]]` and `![[embed]]` in `body` is:
/// the target before any `#fragment` and `|shown text`, as written. Found
/// with the same parser as the indexes, so links inside code are not
/// links; empty names
/// (`[[#heading]]`) are left out.
pub(super) fn link_names(body: &str) -> Vec<Range<usize>> {
    let mut names = Vec::new();
    let mut front = false;
    for (event, range) in events(body) {
        // A property's `[[link]]` value names a note too.
        match event {
            Event::Start(Tag::MetadataBlock(_)) => front = true,
            Event::End(TagEnd::MetadataBlock(_)) => front = false,
            Event::Text(_) if front => {
                for link in props::links(&body[range.clone()]) {
                    let start = range.start + link.target.start;
                    let (name, _) = split_target(&body[start..range.start + link.target.end]);
                    if !name.is_empty() {
                        names.push(start..start + name.len());
                    }
                }
                continue;
            }
            _ => {}
        }
        // An embed, `![[name]]`, is parsed as an image; it names a note
        // the same way.
        let dest_url = match event {
            Event::Start(
                Tag::Link {
                    link_type: LinkType::WikiLink { .. },
                    dest_url,
                    ..
                }
                | Tag::Image {
                    link_type: LinkType::WikiLink { .. },
                    dest_url,
                    ..
                },
            ) => dest_url,
            _ => continue,
        };
        let Some(open) = body[range.clone()].find("[[") else {
            continue;
        };
        let start = range.start + open + 2;
        // Only a target written exactly as the parser read it is rewritten.
        if !body[start..].starts_with(&*dest_url) {
            continue;
        }
        let (name, _) = split_target(&dest_url);
        if !name.is_empty() {
            names.push(start..start + name.len());
        }
    }
    names
}
