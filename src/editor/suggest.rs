//! Link suggestions in the editor (roadmap W1 to W6): the editor's list
//! of the notes, headings or blocks matching the link typed after an
//! open `[[` (`List`, `Editor::key_in`, `Editor::mouse_in`), and linking
//! the chosen one. What the typed link asks for and what matches it is
//! `query`'s (pure); a new `^id` for a chosen block is `ids`'s.
//! Everything works on ranges of the text and note indexes, never on
//! copies of names.
//!
//! The list opens after a key that types or deletes (a character,
//! Backspace, Delete) leaves the cursor in a link's name with notes
//! matching; it is computed again after each such key. While it is open,
//! Up and Down move the highlight (wrapping), Enter and Tab link the
//! highlighted note, Esc closes it; any other key closes it and acts as
//! always. With the mouse (decision 0073, `Editor::mouse_in`), a click on
//! an entry links that note and the wheel over the list moves the
//! highlight; anything else closes it and acts as always.

use std::time::Instant;

mod ids;
mod query;

pub use ids::{BlockRequest, ID_FULL, ID_REFUSED, Random};
pub use query::target;
use query::{Part, block_matches, heading_matches, link_text, matches};

use super::{Editor, EditorAction};

use crate::md::blocks::blocks;
use crate::md::render::{Kind, kind_of};
use crate::notes::{Found, Notes, headings_in};
use crate::shell::keys::{Key, MouseEvent};
use crate::ui::clipboard::Clipboard;
use zeroize::Zeroizing;

/// Rows the list shows at once; the rest scroll.
pub const ROWS: usize = 8;
/// What the open list's entries index into.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The vault's notes (`Notes`).
    Notes,
    /// The headings of a saved note (`Notes::headings`), or with `None`
    /// those of the note being edited, scanned from its text.
    Headings(Option<usize>),
    /// The blocks (`md::blocks`) of a saved note, or with `None` of the
    /// editor's text, kept as ranges in `Editor::blocks`.
    Blocks(Option<usize>),
}

/// Whose blocks `Editor::blocks` holds, for which link, and how long the
/// editor's text was then: typing in that link reuses them, shifted.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct BlocksFor {
    note: Option<usize>,
    link: usize,
    len: usize,
}

/// The open list. No Debug, like the editor that holds it.
pub struct List {
    /// What `entries` index into.
    pub source: Source,
    /// The matches, best first, as indexes into `source`; never empty.
    pub entries: Vec<usize>,
    /// The highlighted row, an index into `entries`.
    pub highlight: usize,
    /// The first row shown; the highlight is always within `ROWS` of it.
    pub top: usize,
}

impl List {
    /// Moves the highlight one row, wrapping at either end, and scrolls
    /// just enough to keep it shown.
    fn step(&mut self, down: bool) {
        let len = self.entries.len();
        if len == 0 {
            return;
        }
        self.highlight = if down {
            (self.highlight + 1) % len
        } else {
            (self.highlight + len - 1) % len
        };
        if self.highlight < self.top {
            self.top = self.highlight;
        } else if self.highlight >= self.top + ROWS {
            self.top = self.highlight + 1 - ROWS;
        }
    }
}

impl Editor {
    /// Which note this editor shows (`None` for one not saved yet) and
    /// whether it is Markdown: `[[#` lists its headings from the text,
    /// and a plain-text note has none. The session sets it on opening
    /// and after the first save.
    pub fn set_note(&mut self, own: Option<usize>, markdown: bool) {
        self.own = own;
        self.markdown = markdown;
    }

    /// Whether the note is Markdown (`set_note`).
    pub fn is_markdown(&self) -> bool {
        self.markdown
    }

    /// `key` with link suggestions over `notes` (see the module comment).
    /// A key the list takes ends a typing run, clears the notice and
    /// disarms Ctrl+Q, like any key that is not typing.
    pub fn key_in(&mut self, key: Key, clipboard: &mut Clipboard, notes: &Notes) -> EditorAction {
        self.block_request = None;
        // The block menu (decision 0085) first: the list is never open
        // with it, and a key it takes must not reopen the list.
        if let Some(action) = self.menu_key(&key) {
            return action;
        }
        let list_key = matches!(key, Key::Up | Key::Down | Key::Enter | Key::Tab | Key::Esc);
        if list_key && let Some(list) = &mut self.suggestions {
            // Cleared first: choosing can leave a notice.
            self.notice = None;
            match key {
                Key::Up | Key::Down => list.step(key == Key::Down),
                Key::Enter | Key::Tab => self.accept(notes),
                _ => self.close_list(),
            }
            self.quit_armed = false;
            self.last_press = None;
            self.buffer.commit();
            return self.requested();
        }
        let typing = matches!(key, Key::Char(_) | Key::Backspace | Key::Delete);
        // Typing or deleting backwards inside a link cannot change the
        // headings elsewhere: the ones scanned for it are kept (the scan
        // of an 8 MiB note took 185 ms a key). Delete can join the next
        // line, so it scans again, like any other key.
        let keeps_headings = matches!(key, Key::Char(_) | Key::Backspace);
        let action = self.key(key, clipboard);
        if keeps_headings {
            self.suggestions = None;
        } else {
            self.close_list();
        }
        if typing {
            self.refresh(notes);
        }
        if self.suggestions.is_none() {
            self.close_list();
        }
        action
    }

    /// `mouse` with link suggestions: `entry` is the list entry under the
    /// pointer (`View::suggestion_at`), if any. A press on an entry links
    /// it, the wheel there moves the highlight; like a key, they end a
    /// typing run, clear the notice and disarm Ctrl+Q. Any other event
    /// goes to `mouse`, which closes the list.
    pub fn mouse_in(
        &mut self,
        event: MouseEvent,
        at: Option<usize>,
        entry: Option<usize>,
        now: Instant,
        notes: &Notes,
    ) -> EditorAction {
        // Only the viewer's mode reports it (decision 0076).
        if event == MouseEvent::Move {
            return EditorAction::Stay;
        }
        self.block_request = None;
        let on_list = entry
            .zip(self.suggestions.as_mut())
            .filter(|(i, list)| *i < list.entries.len());
        let Some((entry, list)) = on_list else {
            self.mouse(event, at, now);
            return EditorAction::Stay;
        };
        // Cleared first: choosing can leave a notice.
        self.notice = None;
        match event {
            MouseEvent::Press => {
                list.highlight = entry;
                self.accept(notes);
            }
            MouseEvent::WheelUp | MouseEvent::WheelDown => {
                list.step(event == MouseEvent::WheelDown)
            }
            // No drag starts on the list, and a right click is not the
            // list's: nothing to do.
            MouseEvent::Drag | MouseEvent::Release | MouseEvent::Move | MouseEvent::RightPress => {}
        }
        self.quit_armed = false;
        self.last_press = None;
        self.pressed = false;
        self.buffer.commit();
        self.requested()
    }

    /// `LinkBlock` when choosing left a `BlockRequest` for the session.
    fn requested(&self) -> EditorAction {
        if self.block_request.is_some() {
            EditorAction::LinkBlock
        } else {
            EditorAction::Stay
        }
    }

    /// The request a `LinkBlock` action stands for, taken once.
    pub fn take_block_request(&mut self) -> Option<BlockRequest> {
        self.block_request.take()
    }

    /// The open list, for the view.
    pub fn suggestions(&self) -> Option<&List> {
        self.suggestions.as_ref()
    }

    /// The text of the open list's entry at `row` (an index into
    /// `entries`), for the view: a dimmed part, the text, and a dimmed end.
    /// A note is its folder and title, a heading `# ` and its text, a
    /// block its first line and its ` ^id`. None past the list or for an
    /// index its source does not have.
    pub fn suggestion_label<'a>(
        &'a self,
        row: usize,
        notes: &'a Notes,
    ) -> Option<(&'a str, &'a str, &'a str)> {
        let list = self.suggestions.as_ref()?;
        let &entry = list.entries.get(row)?;
        match list.source {
            // An alias (LK6): marked as Obsidian marks it, its note's name
            // dimmed after it.
            Source::Notes if entry >= notes.len() => {
                let alias = notes.aliases().get(entry - notes.len())?;
                Some(("↪ ", alias.alias.as_str(), alias.after.as_str()))
            }
            Source::Notes => {
                let name = (entry < notes.len()).then(|| notes.name(entry))?;
                let (folder, title) = match name.rfind('/') {
                    Some(at) => name.split_at(at + 1),
                    None => ("", name),
                };
                Some((folder, title, ""))
            }
            Source::Headings(note) => Some(("# ", self.heading(note, entry, notes)?, "")),
            Source::Blocks(note) => {
                let body = self.blocks_text(note, notes)?;
                let block = self.blocks.get(entry)?;
                let text = body.get(block.text.clone())?;
                let first = text.split('\n').next().unwrap_or("").trim_end();
                // ` ^id`: the id and the ` ^` before it.
                let id = block
                    .id
                    .clone()
                    .and_then(|id| body.get(id.start.checked_sub(2)?..id.end));
                let first = match (id, text.contains('\n')) {
                    // On one line, the text stops before its id.
                    (Some(id), false) => first.strip_suffix(id).unwrap_or(first).trim_end(),
                    _ => first,
                };
                Some(("", first, id.unwrap_or("")))
            }
        }
    }

    /// The text `Source::Blocks(note)` ranges point into: a saved note's
    /// body, or the editor's text.
    fn blocks_text<'a>(&'a self, note: Option<usize>, notes: &'a Notes) -> Option<&'a str> {
        match note {
            Some(note) if note < notes.len() => Some(notes.note(note).body.as_str()),
            Some(_) => None,
            None => Some(self.text()),
        }
    }

    /// Heading `entry` of `note` (saved) or of the editor's text (`None`).
    fn heading<'a>(
        &'a self,
        note: Option<usize>,
        entry: usize,
        notes: &'a Notes,
    ) -> Option<&'a str> {
        let all = match note {
            Some(note) if note < notes.len() => notes.headings(note),
            Some(_) => return None,
            None => &self.own_headings,
        };
        all.get(entry).map(|h| h.as_str())
    }

    /// Closes the list and drops the headings and blocks scanned for it.
    pub(super) fn close_list(&mut self) {
        self.suggestions = None;
        self.own_headings = Vec::new();
        self.own_headings_at = None;
        self.blocks = Vec::new();
        self.blocks_for = None;
    }

    /// Loads the blocks of `note` (or of the editor's text) for the link
    /// starting at `link`: parsed once per link; while typing in that
    /// link the editor's text changes only after `link`, so the kept
    /// ranges past it move by the change in length (each use checks its
    /// range again). A plain-text note has none.
    fn load_blocks(&mut self, note: Option<usize>, link: usize, notes: &Notes) {
        let len = self.text().len();
        match self.blocks_for {
            Some(f) if f.note == note && f.link == link => {
                if note.is_none() && f.len != len {
                    // The line typed in, as the parser ends lines (`\n`,
                    // `\r`); it ended `len - f.len` earlier before.
                    let text = self.text();
                    let ends = ['\n', '\r'];
                    let line_start = text[..link].rfind(ends).map_or(0, |at| at + 1);
                    let line_end = text[self.cursor..]
                        .find(ends)
                        .map_or(len, |at| self.cursor + at);
                    let old_line_end = (line_end + f.len).saturating_sub(len);
                    let trimmed_end = line_start + text[line_start..line_end].trim_end().len();
                    let moved = |at: usize| match at {
                        at if at <= link => at,
                        at if len > f.len => at + (len - f.len),
                        at => at.saturating_sub(f.len - len),
                    };
                    for block in &mut self.blocks {
                        // A block ending on that line ends where the line's
                        // text does, trailing space left out, as `blocks`
                        // finds it: typing a space there moves nothing,
                        // typing after spaces moves it past them (found by
                        // the editor's property test).
                        let end = block.text.end;
                        let end = if end > link && end <= old_line_end {
                            trimmed_end
                        } else {
                            moved(end)
                        };
                        block.text = moved(block.text.start)..end;
                        block.id = block.id.clone().map(|id| moved(id.start)..moved(id.end));
                    }
                }
            }
            _ => {
                self.blocks = match note {
                    Some(note) if note < notes.len() => {
                        let saved = notes.note(note);
                        if kind_of(saved.title.as_str()) == Kind::Markdown {
                            blocks(saved.body.as_str())
                        } else {
                            Vec::new()
                        }
                    }
                    Some(_) => Vec::new(),
                    None if self.markdown => blocks(self.text()),
                    None => Vec::new(),
                };
            }
        }
        self.blocks_for = Some(BlocksFor { note, link, len });
    }

    /// Opens the list for the cursor's place: only with nothing selected,
    /// in a link's name or after its `#`, and with at least one match.
    fn refresh(&mut self, notes: &Notes) {
        if self.selection().is_some() {
            return;
        }
        let Some(q) = target(self.text(), self.cursor) else {
            return;
        };
        let (source, found) = match q.fragment {
            None => (Source::Notes, matches(&self.text()[q.name], notes)),
            Some((Part::Heading, typed)) => {
                let Some(note) = self.fragment_note(&self.text()[q.name.clone()], notes) else {
                    return;
                };
                // Scanned once per link (`key_in` keeps them while typing
                // in it); a plain-text note has none.
                if note.is_none() && self.own_headings_at != Some(q.name.start) {
                    self.own_headings = if self.markdown {
                        headings_in(self.text())
                    } else {
                        Vec::new()
                    };
                    self.own_headings_at = Some(q.name.start);
                }
                let all = match note {
                    Some(note) => notes.headings(note),
                    None => &self.own_headings,
                };
                let found = heading_matches(&self.text()[typed], all);
                (Source::Headings(note), found)
            }
            Some((Part::Block, typed)) => {
                let Some(note) = self.fragment_note(&self.text()[q.name.clone()], notes) else {
                    return;
                };
                self.load_blocks(note, q.name.start, notes);
                let Some(body) = self.blocks_text(note, notes) else {
                    return;
                };
                let found = block_matches(&self.text()[typed], body, &self.blocks);
                (Source::Blocks(note), found)
            }
        };
        if found.is_empty() {
            self.close_list();
        } else {
            self.suggestions = Some(List {
                source,
                entries: found,
                highlight: 0,
                top: 0,
            });
        }
    }

    /// Whose headings or blocks `[[name#` lists: `Some(None)` for the
    /// note being edited (an empty name, or its own), `Some(Some(note))`
    /// for the one other note `name` finds, `None` when it finds none or
    /// several.
    fn fragment_note(&self, name: &str, notes: &Notes) -> Option<Option<usize>> {
        if name.is_empty() {
            return Some(None);
        }
        match notes.find(name) {
            Found::One(note) if Some(note) == self.own => Some(None),
            Found::One(note) => Some(Some(note)),
            _ => None,
        }
    }

    /// Enter, Tab or a click: the typed name, or the text after `#`,
    /// becomes the highlighted entry's link text, and the cursor goes past
    /// the `]]` after it, added if missing. One undo step (the caller
    /// commits before; this commits after).
    fn accept(&mut self, notes: &Notes) {
        let list = self.suggestions.take();
        let own_headings = std::mem::take(&mut self.own_headings);
        let all_blocks = std::mem::take(&mut self.blocks);
        self.close_list();
        let (Some(list), Some(q)) = (list, target(self.text(), self.cursor)) else {
            return;
        };
        // A block's id, copied out of the text it may be in (zeroizing).
        let id: Zeroizing<String>;
        // A link chosen by alias, `title|alias` (LK6).
        let aliased: Zeroizing<String>;
        // The list was made from these notes and this text; the checks
        // keep a stale index from panicking.
        let Some(&entry) = list.entries.get(list.highlight) else {
            return;
        };
        let (range, link) = match (list.source, q.fragment) {
            (Source::Notes, None) if entry < notes.len() => (q.name, link_text(notes, entry)),
            // As Obsidian writes it: the note, the alias its shown text.
            (Source::Notes, None) => {
                let Some(alias) = notes.aliases().get(entry - notes.len()) else {
                    return;
                };
                let to = link_text(notes, alias.note);
                let mut link =
                    Zeroizing::new(String::with_capacity(to.len() + 1 + alias.alias.len()));
                link.push_str(to);
                link.push('|');
                link.push_str(&alias.alias);
                aliased = link;
                (q.name, aliased.as_str())
            }
            (Source::Headings(note), Some((Part::Heading, typed))) => {
                let heading = match note {
                    Some(note) if note < notes.len() => notes.headings(note).get(entry),
                    Some(_) => None,
                    None => own_headings.get(entry),
                };
                let Some(heading) = heading else {
                    return;
                };
                (typed, heading.as_str())
            }
            (Source::Blocks(note), Some((Part::Block, typed))) => {
                let Some(block) = all_blocks.get(entry) else {
                    return;
                };
                let found = self
                    .blocks_text(note, notes)
                    .zip(block.id.clone())
                    .and_then(|(body, range)| body.get(range));
                let Some(found) = found else {
                    // It gets a new id with the link: in the edited text
                    // here, in another note saved there first.
                    match note {
                        None => self.link_new_id(block, typed),
                        Some(note) => self.request_new_id(note, block, typed, notes),
                    }
                    return;
                };
                id = Zeroizing::new(found.to_owned());
                (typed, id.as_str())
            }
            _ => return,
        };
        self.buffer.commit();
        self.anchor = Some(range.start);
        if self.replace_selection(link) {
            if self.text()[self.cursor..].starts_with("]]") {
                // `collapse` snaps: a `]` can carry an accent.
                self.collapse(self.cursor + 2);
            } else {
                self.replace_selection("]]");
            }
        }
        self.buffer.commit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::tests::{note, notes};
    use proptest::prelude::*;

    pub(super) fn sample() -> Notes {
        notes(vec![
            note(1, "", "Restic Backup", ""),
            note(2, "work", "plan", ""),
            note(3, "", "plan", ""),
            note(4, "home", "Garden plan", ""),
            note(5, "home", "todo.txt", ""),
            note(6, "", "Ünïcode", ""),
        ])
    }

    /// An editor on `text` with the cursor at its end, and a clipboard.
    pub(super) fn at_end(text: &str) -> (Editor, Clipboard) {
        let mut ed = Editor::new(text).unwrap();
        ed.key(Key::Ctrl('a'), &mut Clipboard::default());
        ed.key(Key::Right, &mut Clipboard::default());
        (ed, Clipboard::default())
    }

    /// Sends `keys` through `key_in` over `n`.
    pub(super) fn send(
        ed: &mut Editor,
        clip: &mut Clipboard,
        n: &Notes,
        keys: impl IntoIterator<Item = Key>,
    ) {
        for key in keys {
            ed.key_in(key, clip, n);
        }
    }

    /// The names the open list shows, in order (an alias as `↪ alias`);
    /// empty when closed.
    fn listed(ed: &Editor, n: &Notes) -> Vec<String> {
        ed.suggestions().map_or_else(Vec::new, |list| {
            let name = |i: usize| match i.checked_sub(n.len()) {
                None => n.name(i).to_owned(),
                Some(k) => format!("↪ {}", n.aliases()[k].alias.as_str()),
            };
            list.entries.iter().map(|&i| name(i)).collect()
        })
    }

    /// Aliases (LK6): listed with the notes, matched and sorted as titles,
    /// drawn `↪ alias` with the note's name dimmed after it; choosing one
    /// writes `[[title|alias]]` (the full name when the title is shared),
    /// as Obsidian does. A blank alias is none.
    #[test]
    fn aliases_are_suggested_and_written_as_shown_text() {
        let n = notes(vec![
            note(
                1,
                "animals",
                "Dog",
                "---\naliases:\n  - Doggo\n  - Woofer\n  - \"\"\n  - a]]b\n  - x|y\n---\n",
            ),
            note(2, "", "Woofer park", ""),
            note(3, "work", "plan", "---\nAliases: Roadmap\n---\n"),
            note(4, "", "plan", ""),
        ]);
        let (mut ed, mut clip) = at_end("");
        send(&mut ed, &mut clip, &n, chars("[[woof"));
        assert_eq!(listed(&ed, &n), ["↪ Woofer", "Woofer park"]);
        assert_eq!(
            ed.suggestion_label(0, &n),
            Some(("↪ ", "Woofer", "  animals/Dog"))
        );
        send(&mut ed, &mut clip, &n, [Key::Enter]);
        assert_eq!(ed.text(), "[[Dog|Woofer]]");
        // A shared title: the full name.
        let (mut ed, mut clip) = at_end("");
        send(&mut ed, &mut clip, &n, chars("[[road"));
        assert_eq!(listed(&ed, &n), ["↪ Roadmap"]);
        send(&mut ed, &mut clip, &n, [Key::Tab]);
        assert_eq!(ed.text(), "[[work/plan|Roadmap]]");
        // An alias is no link target, and one that would end its link
        // is not offered (LK9).
        assert_eq!(n.find("Doggo"), Found::None);
        let offered: Vec<&str> = n.aliases().iter().map(|a| a.alias.as_str()).collect();
        assert_eq!(offered, ["Doggo", "Woofer", "Roadmap"]);
    }

    pub(super) fn chars(text: &str) -> Vec<Key> {
        text.chars().map(Key::Char).collect()
    }

    #[test]
    fn typing_brackets_opens_and_letters_filter() {
        let n = sample();
        let (mut ed, mut clip) = at_end("see ");
        send(&mut ed, &mut clip, &n, chars("[["));
        // The brackets closed themselves; the list holds every note.
        assert_eq!(ed.text(), "see [[]]");
        assert_eq!(listed(&ed, &n).len(), 6);
        send(&mut ed, &mut clip, &n, chars("pla"));
        assert_eq!(listed(&ed, &n), ["plan", "work/plan", "home/Garden plan"]);
        // Back to `p`, which `Restic Backup` holds too.
        send(&mut ed, &mut clip, &n, [Key::Backspace, Key::Backspace]);
        assert_eq!(
            listed(&ed, &n),
            ["plan", "work/plan", "home/Garden plan", "Restic Backup"]
        );
        // No match closes it; Enter is then a line break.
        send(&mut ed, &mut clip, &n, chars("zz"));
        assert!(ed.suggestions().is_none());
        send(&mut ed, &mut clip, &n, [Key::Enter]);
        assert_eq!(ed.text(), "see [[pzz\n]]");
    }

    /// In a live table's cell (step TB4), Tab still links while the list
    /// is open; once it is closed, Tab and Shift+Tab move between cells
    /// (in the last cell Tab adds a row, step TC1, and pads, step TP2).
    #[test]
    fn tab_links_in_a_live_table_cell_while_the_list_is_open() {
        let n = sample();
        let (mut ed, mut clip) = at_end("| a | b |\n|---|---|\n| x | ");
        ed.set_live(true);
        send(&mut ed, &mut clip, &n, chars("[[gar"));
        assert!(ed.suggestions().is_some());
        send(&mut ed, &mut clip, &n, [Key::Tab]);
        assert_eq!(ed.text(), "| a | b |\n|---|---|\n| x | [[Garden plan]]");
        // The last cell: Tab adds a row and pads the table; Shift+Tab
        // goes back to the link's cell, then to `x`.
        send(&mut ed, &mut clip, &n, [Key::Tab]);
        let want = concat!(
            "| a   | b               |\n",
            "| --- | --------------- |\n",
            "| x   | [[Garden plan]] |\n",
            "|     |                 |",
        );
        assert_eq!(ed.text(), want);
        assert_eq!(ed.cursor(), want.rfind('\n').unwrap() + 3);
        send(&mut ed, &mut clip, &n, [Key::BackTab, Key::BackTab]);
        assert_eq!(ed.cursor(), ed.text().find('x').unwrap());
    }

    #[test]
    fn enter_and_tab_link_the_highlighted_note() {
        let n = sample();
        for accept in [Key::Enter, Key::Tab] {
            let (mut ed, mut clip) = at_end("");
            send(&mut ed, &mut clip, &n, chars("[[pla"));
            send(&mut ed, &mut clip, &n, [Key::Down, accept]);
            // `work/plan` needs its folder: `plan` alone is the other note.
            assert_eq!(ed.text(), "[[work/plan]]");
            assert_eq!(ed.cursor(), ed.text().len());
            assert!(ed.suggestions().is_none());
            assert!(ed.is_dirty());
        }
        // An embed, and text after the link.
        let (mut ed, mut clip) = at_end("");
        send(&mut ed, &mut clip, &n, chars("![[gar"));
        send(&mut ed, &mut clip, &n, [Key::Enter]);
        send(&mut ed, &mut clip, &n, chars(" ok"));
        assert_eq!(ed.text(), "![[Garden plan]] ok");
    }

    #[test]
    fn missing_closers_are_added() {
        let n = sample();
        // A `[[` typed before a word does not close itself.
        let (mut ed, mut clip) = at_end("[[re");
        send(&mut ed, &mut clip, &n, chars("s"));
        send(&mut ed, &mut clip, &n, [Key::Enter]);
        assert_eq!(ed.text(), "[[Restic Backup]]");
        assert_eq!(ed.cursor(), ed.text().len());
        // One `]` there is not a closed link: both are added after the name.
        let (mut ed, mut clip) = at_end("[[re]");
        send(&mut ed, &mut clip, &n, [Key::Left]);
        send(&mut ed, &mut clip, &n, chars("s"));
        send(&mut ed, &mut clip, &n, [Key::Enter]);
        assert_eq!(ed.text(), "[[Restic Backup]]]");
    }

    #[test]
    fn one_undo_takes_the_link_back() {
        let n = sample();
        let (mut ed, mut clip) = at_end("");
        send(&mut ed, &mut clip, &n, chars("[[res"));
        send(&mut ed, &mut clip, &n, [Key::Enter]);
        assert_eq!(ed.text(), "[[Restic Backup]]");
        ed.key_in(Key::Ctrl('z'), &mut clip, &n);
        assert_eq!(ed.text(), "[[res]]");
        ed.key_in(Key::Ctrl('y'), &mut clip, &n);
        assert_eq!(ed.text(), "[[Restic Backup]]");
    }

    #[test]
    fn up_and_down_wrap_and_scroll() {
        let list: Vec<_> = (0..12u8)
            .map(|i| note(i, "", &format!("n{i:02}"), ""))
            .collect();
        let n = notes(list);
        let (mut ed, mut clip) = at_end("");
        send(&mut ed, &mut clip, &n, chars("[["));
        let place = |ed: &Editor| {
            let list = ed.suggestions().unwrap();
            (list.highlight, list.top)
        };
        assert_eq!(place(&ed), (0, 0));
        send(&mut ed, &mut clip, &n, [Key::Up]);
        assert_eq!(place(&ed), (11, 4));
        send(&mut ed, &mut clip, &n, [Key::Down]);
        assert_eq!(place(&ed), (0, 0));
        send(&mut ed, &mut clip, &n, (0..8).map(|_| Key::Down));
        assert_eq!(place(&ed), (8, 1));
        send(&mut ed, &mut clip, &n, [Key::Up, Key::Up]);
        assert_eq!(place(&ed), (6, 1));
        // Moving the highlight never touches the text.
        assert_eq!(ed.text(), "[[]]");
    }

    #[test]
    fn esc_and_other_keys_close_the_list() {
        let n = sample();
        let (mut ed, mut clip) = at_end("");
        send(&mut ed, &mut clip, &n, chars("[[p"));
        send(&mut ed, &mut clip, &n, [Key::Esc]);
        assert!(ed.suggestions().is_none());
        assert_eq!(ed.text(), "[[p]]");
        // Closed, Down and Tab do what they always do.
        send(&mut ed, &mut clip, &n, [Key::Tab]);
        assert_eq!(ed.text(), "[[p\t]]");
        assert!(ed.suggestions().is_none());
        // Typing opens it again.
        send(&mut ed, &mut clip, &n, [Key::Backspace]);
        assert!(ed.suggestions().is_some());
        // A key the list does not take closes it and acts as always.
        send(&mut ed, &mut clip, &n, [Key::Left]);
        assert!(ed.suggestions().is_none());
        assert_eq!(ed.cursor(), 2);
        // So does the mouse.
        send(&mut ed, &mut clip, &n, [Key::Right, Key::Char('l')]);
        assert!(ed.suggestions().is_some());
        ed.mouse(
            crate::shell::keys::MouseEvent::WheelUp,
            None,
            std::time::Instant::now(),
        );
        assert!(ed.suggestions().is_none());
    }

    /// Sends a mouse `event` through `mouse_in`.
    fn click(
        ed: &mut Editor,
        n: &Notes,
        event: MouseEvent,
        at: Option<usize>,
        entry: Option<usize>,
    ) {
        ed.mouse_in(event, at, entry, Instant::now(), n);
    }

    #[test]
    fn a_click_on_an_entry_links_it() {
        let n = sample();
        let (mut ed, mut clip) = at_end("");
        send(&mut ed, &mut clip, &n, chars("[[pla"));
        // `plan`, `work/plan`, `home/Garden plan`: the third, by a press
        // and its release.
        click(&mut ed, &n, MouseEvent::Press, Some(0), Some(2));
        click(&mut ed, &n, MouseEvent::Release, Some(0), Some(2));
        assert_eq!(ed.text(), "[[Garden plan]]");
        assert_eq!(ed.cursor(), ed.text().len());
        assert!(ed.suggestions().is_none());
        ed.key_in(Key::Ctrl('z'), &mut clip, &n);
        assert_eq!(ed.text(), "[[pla]]");
    }

    #[test]
    fn the_wheel_over_the_list_moves_the_highlight() {
        let n = sample();
        let (mut ed, mut clip) = at_end("");
        send(&mut ed, &mut clip, &n, chars("[[pla"));
        let highlight = |ed: &Editor| ed.suggestions().map(|l| l.highlight);
        click(&mut ed, &n, MouseEvent::WheelDown, None, Some(0));
        assert_eq!(highlight(&ed), Some(1));
        click(&mut ed, &n, MouseEvent::WheelUp, None, Some(0));
        click(&mut ed, &n, MouseEvent::WheelUp, None, Some(0));
        assert_eq!(highlight(&ed), Some(2));
        // A drag or a release over it changes nothing.
        click(&mut ed, &n, MouseEvent::Drag, Some(0), Some(1));
        click(&mut ed, &n, MouseEvent::Release, Some(0), Some(1));
        assert_eq!(highlight(&ed), Some(2));
        assert_eq!(ed.text(), "[[pla]]");
    }

    #[test]
    fn the_mouse_elsewhere_closes_the_list() {
        let n = sample();
        let (mut ed, mut clip) = at_end("");
        // A press on the text: the list closes, the cursor moves.
        send(&mut ed, &mut clip, &n, chars("[[pla"));
        click(&mut ed, &n, MouseEvent::Press, Some(0), None);
        assert!(ed.suggestions().is_none());
        assert_eq!(ed.cursor(), 0);
        // The wheel off the list: closes it, moves as always.
        send(
            &mut ed,
            &mut clip,
            &n,
            [Key::End, Key::Left, Key::Left, Key::Backspace],
        );
        assert!(ed.suggestions().is_some());
        click(&mut ed, &n, MouseEvent::WheelUp, None, None);
        assert!(ed.suggestions().is_none());
        // An entry past the list's end counts as off it.
        send(&mut ed, &mut clip, &n, chars("a"));
        click(&mut ed, &n, MouseEvent::Press, Some(1), Some(3));
        assert!(ed.suggestions().is_none());
        assert_eq!(ed.text(), "[[pla]]");
        assert_eq!(ed.cursor(), 1);
        // With the list closed, an entry is ignored: a plain click.
        click(&mut ed, &n, MouseEvent::Press, Some(2), Some(0));
        assert_eq!(ed.cursor(), 2);
        assert_eq!(ed.text(), "[[pla]]");
    }

    /// The open list's rows as the view shows them (dimmed part + rest).
    pub(super) fn rows_of(ed: &Editor, n: &Notes) -> Vec<String> {
        ed.suggestions().map_or_else(Vec::new, |list| {
            (0..list.entries.len())
                .map(|i| {
                    let (dim, text, end) = ed.suggestion_label(i, n).unwrap();
                    format!("{dim}{text}{end}")
                })
                .collect()
        })
    }

    /// Notes with headings: `plan` (and `work/plan`), a text note, two
    /// `dup`s in folders.
    fn with_headings() -> Notes {
        notes(vec![
            note(
                1,
                "",
                "plan",
                "# Checks\n\n## Release checks\n\n## Sign `key`\n\n# Bad ]] one\n\n# a|b\n\n## Checklist\n",
            ),
            note(2, "work", "other", "# Other heading\n"),
            note(3, "", "todo.txt", "# not a heading\n"),
            note(4, "a", "dup", "# A\n"),
            note(5, "b", "dup", "# B\n"),
        ])
    }

    #[test]
    fn hash_lists_the_notes_headings() {
        let n = with_headings();
        let (mut ed, mut clip) = at_end("see ");
        send(&mut ed, &mut clip, &n, chars("[[plan#"));
        // In the note's order; the ones with `]` or `|` left out; inline
        // code as the index reads it.
        assert_eq!(
            rows_of(&ed, &n),
            ["# Checks", "# Release checks", "# Sign key", "# Checklist"]
        );
        assert!(matches!(
            ed.suggestions().unwrap().source,
            Source::Headings(Some(0))
        ));
        // Filtered by words; starting with the text first.
        send(&mut ed, &mut clip, &n, chars("check"));
        assert_eq!(
            rows_of(&ed, &n),
            ["# Checks", "# Checklist", "# Release checks"]
        );
        send(&mut ed, &mut clip, &n, [Key::Down, Key::Down, Key::Enter]);
        assert_eq!(ed.text(), "see [[plan#Release checks]]");
        assert_eq!(ed.cursor(), ed.text().len());
        assert!(n.resolve(1, "plan#Release checks").is_ok());
    }

    #[test]
    fn no_headings_without_one_markdown_note() {
        let n = with_headings();
        // Missing, ambiguous, a text note, no match.
        for typed in ["[[nope#", "[[dup#", "[[todo.txt#", "[[todo#", "[[plan#zzz"] {
            let (mut ed, mut clip) = at_end("");
            send(&mut ed, &mut clip, &n, chars(typed));
            assert!(ed.suggestions().is_none(), "{typed}");
        }
        // A folder disambiguates.
        let (mut ed, mut clip) = at_end("");
        send(&mut ed, &mut clip, &n, chars("[[a/dup#"));
        assert_eq!(rows_of(&ed, &n), ["# A"]);
        send(&mut ed, &mut clip, &n, [Key::Tab]);
        assert_eq!(ed.text(), "[[a/dup#A]]");
    }

    #[test]
    fn hash_alone_lists_the_edited_texts_headings() {
        let n = with_headings();
        // Unsaved text, headings typed just now.
        let (mut ed, mut clip) = at_end("# Intro\n\n## Next step\n\n");
        send(&mut ed, &mut clip, &n, chars("[[#"));
        assert_eq!(rows_of(&ed, &n), ["# Intro", "# Next step"]);
        assert!(matches!(
            ed.suggestions().unwrap().source,
            Source::Headings(None)
        ));
        send(&mut ed, &mut clip, &n, chars("ne"));
        send(&mut ed, &mut clip, &n, [Key::Enter]);
        assert!(ed.text().ends_with("[[#Next step]]"));
        // Its own name means its own text too, not the saved one.
        let (mut ed, mut clip) = at_end("# Fresh\n\n");
        ed.set_note(Some(0), true);
        send(&mut ed, &mut clip, &n, chars("[[plan#"));
        assert_eq!(rows_of(&ed, &n), ["# Fresh"]);
        // A plain-text note has none.
        let (mut ed, mut clip) = at_end("# Not one\n\n");
        ed.set_note(None, false);
        send(&mut ed, &mut clip, &n, chars("[[#"));
        assert!(ed.suggestions().is_none());
        // Closing the list drops the scanned headings.
        let (mut ed, mut clip) = at_end("# Intro\n\n");
        send(&mut ed, &mut clip, &n, chars("[[#"));
        send(&mut ed, &mut clip, &n, [Key::Esc]);
        assert!(ed.own_headings.is_empty());
    }

    #[test]
    fn own_headings_are_scanned_once_per_link() {
        let n = with_headings();
        let (mut ed, mut clip) = at_end("# Intro\n\n");
        send(&mut ed, &mut clip, &n, chars("[[#"));
        let at = ed.own_headings_at;
        assert!(at.is_some());
        // Typing and Backspace in the link keep them.
        send(&mut ed, &mut clip, &n, chars("In"));
        send(&mut ed, &mut clip, &n, [Key::Backspace]);
        assert_eq!(ed.own_headings_at, at);
        assert_eq!(rows_of(&ed, &n), ["# Intro"]);
        // Any other key drops them; a list after it scans again.
        send(&mut ed, &mut clip, &n, [Key::Delete]);
        assert!(ed.own_headings_at.is_some(), "Delete scans again");
        send(&mut ed, &mut clip, &n, [Key::Left]);
        assert!(ed.own_headings.is_empty());
        assert_eq!(ed.own_headings_at, None);
        // A note list never keeps them.
        send(&mut ed, &mut clip, &n, [Key::End]);
        send(&mut ed, &mut clip, &n, chars(" [[p"));
        assert!(ed.own_headings.is_empty());
    }

    /// Notes with blocks: `plan` (ids on some), a text note.
    pub(super) fn with_blocks() -> Notes {
        notes(vec![
            note(
                1,
                "",
                "plan",
                "# Title\n\nFirst paragraph ^p1\n\nTwo lines\nend here ^p2\n\nNo id here\n\n- item ^i-1\n- other item\n",
            ),
            note(2, "", "todo.txt", "line ^t\n"),
        ])
    }

    #[test]
    fn caret_lists_the_notes_blocks() {
        let n = with_blocks();
        let (mut ed, mut clip) = at_end("see ");
        send(&mut ed, &mut clip, &n, chars("[[plan#^"));
        assert_eq!(
            rows_of(&ed, &n),
            [
                "First paragraph ^p1",
                "Two lines ^p2",
                "No id here",
                "item ^i-1",
                "other item"
            ]
        );
        assert!(matches!(
            ed.suggestions().unwrap().source,
            Source::Blocks(Some(0))
        ));
        // The id is the dimmed end, apart from the text.
        assert_eq!(
            ed.suggestion_label(1, &n).map(|l| (l.1, l.2)),
            Some(("Two lines", " ^p2"))
        );
        // Filtered by the words of the whole block.
        send(&mut ed, &mut clip, &n, chars("end"));
        assert_eq!(rows_of(&ed, &n), ["Two lines ^p2"]);
        send(&mut ed, &mut clip, &n, [Key::Enter]);
        assert_eq!(ed.text(), "see [[plan#^p2]]");
        assert!(n.resolve(1, "plan#^p2").is_ok());
    }

    #[test]
    fn caret_alone_lists_the_edited_texts_blocks_while_typing() {
        let n = with_blocks();
        let (mut ed, mut clip) = at_end("Kept one ^k\n\nAfter\n\nsee ");
        send(&mut ed, &mut clip, &n, chars("[[#^"));
        // Its own blocks, the one being typed in too.
        assert_eq!(rows_of(&ed, &n), ["Kept one ^k", "After", "see [[#^]]"]);
        let link = ed.blocks_for.map(|f| f.link);
        // Typed and deleted in the link: the same parse, its ranges moved.
        // All three hold an `e`; none starts with one: the note's order.
        send(&mut ed, &mut clip, &n, chars("e"));
        assert_eq!(rows_of(&ed, &n), ["Kept one ^k", "After", "see [[#^e]]"]);
        send(&mut ed, &mut clip, &n, chars("x"));
        assert_eq!(rows_of(&ed, &n), ["see [[#^ex]]"]);
        send(&mut ed, &mut clip, &n, [Key::Backspace, Key::Backspace]);
        assert_eq!(rows_of(&ed, &n), ["Kept one ^k", "After", "see [[#^]]"]);
        assert_eq!(ed.blocks_for.map(|f| f.link), link);
        // Without the `^` it is a heading list: none here, so closed.
        send(&mut ed, &mut clip, &n, [Key::Backspace]);
        assert!(ed.suggestions().is_none());
        assert!(ed.blocks.is_empty());
    }

    #[test]
    fn a_click_links_a_heading() {
        let n = with_headings();
        let (mut ed, mut clip) = at_end("");
        send(&mut ed, &mut clip, &n, chars("[[plan#"));
        click(&mut ed, &n, MouseEvent::Press, Some(0), Some(3));
        assert_eq!(ed.text(), "[[plan#Checklist]]");
        assert!(ed.suggestions().is_none());
    }

    /// Headings and blocks take the same keys and mouse as notes: the
    /// wheel and Up/Down move the highlight, Tab and a click link the
    /// highlighted or clicked entry, Esc closes without a change.
    #[test]
    fn mouse_and_keys_act_alike_on_every_list() {
        let highlight = |ed: &Editor| ed.suggestions().map(|l| l.highlight);
        for (n, typed, second) in [
            (with_headings(), "[[plan#", "[[plan#Release checks]]"),
            (with_blocks(), "[[plan#^", "[[plan#^p2]]"),
        ] {
            // The wheel and the arrows, then Tab.
            let (mut ed, mut clip) = at_end("");
            send(&mut ed, &mut clip, &n, chars(typed));
            click(&mut ed, &n, MouseEvent::WheelDown, None, Some(0));
            assert_eq!(highlight(&ed), Some(1), "{typed}");
            send(&mut ed, &mut clip, &n, [Key::Down, Key::Up]);
            assert_eq!(highlight(&ed), Some(1), "{typed}");
            send(&mut ed, &mut clip, &n, [Key::Tab]);
            assert_eq!(ed.text(), second);
            // A click on the second row.
            let (mut ed, mut clip) = at_end("");
            send(&mut ed, &mut clip, &n, chars(typed));
            click(&mut ed, &n, MouseEvent::Press, None, Some(1));
            assert_eq!(ed.text(), second);
            assert!(ed.suggestions().is_none());
            // Esc, and a click off the list, close it unchanged.
            for close in [Some(Key::Esc), None] {
                let (mut ed, mut clip) = at_end("");
                send(&mut ed, &mut clip, &n, chars(typed));
                let before = ed.text().to_owned();
                match close {
                    Some(key) => send(&mut ed, &mut clip, &n, [key]),
                    None => click(&mut ed, &n, MouseEvent::Press, Some(0), None),
                }
                assert!(ed.suggestions().is_none(), "{typed}");
                assert_eq!(ed.text(), before);
            }
        }
    }

    #[test]
    fn list_keys_disarm_quit_and_clear_the_notice() {
        let n = sample();
        let (mut ed, mut clip) = at_end("");
        send(&mut ed, &mut clip, &n, chars("[[p"));
        // Ctrl+Q with unsaved changes asks to save and close, and arms
        // (for a failed save)...
        assert_eq!(
            ed.key_in(Key::Ctrl('q'), &mut clip, &n),
            EditorAction::SaveAndClose
        );
        send(
            &mut ed,
            &mut clip,
            &n,
            [Key::Backspace, Key::Char('p'), Key::Down],
        );
        // ...and a list key disarmed it: Ctrl+Q saves again first.
        assert!(ed.notice().is_none());
        assert_eq!(
            ed.key_in(Key::Ctrl('q'), &mut clip, &n),
            EditorAction::SaveAndClose
        );
    }

    proptest! {
        /// Any headings: every heading the list offers, chosen with Enter,
        /// writes a link that resolves to that note, in another note
        /// (`[[t#`) and in the note being edited (`[[#`).
        #[test]
        fn heading_links_resolve(
            headings in prop::collection::vec("[a-cé \\[\\]|#^`*]{1,8}", 1..6),
            levels in prop::collection::vec(1usize..4, 6),
            pick in any::<prop::sample::Index>(),
            own in any::<bool>(),
        ) {
            let body: String = headings
                .iter()
                .zip(&levels)
                .map(|(h, &level)| format!("{} {h}\n\n", "#".repeat(level)))
                .collect();
            let (start, typed) = if own { (body.as_str(), "[[#") } else { ("", "[[t#") };
            let n = notes(vec![note(1, "", "t", &body)]);
            let (mut ed, mut clip) = at_end(start);
            ed.set_note(own.then_some(0), true);
            send(&mut ed, &mut clip, &n, chars(typed));
            let Some(list) = ed.suggestions() else {
                // Every heading held a link character, or none parsed.
                return Ok(());
            };
            let downs = pick.index(list.entries.len());
            send(&mut ed, &mut clip, &n, (0..downs).map(|_| Key::Down));
            send(&mut ed, &mut clip, &n, [Key::Enter]);
            let text = ed.text().to_owned();
            prop_assert!(text.ends_with("]]"), "{:?}", text);
            let link = &text[text.rfind("[[").unwrap() + 2..text.len() - 2];
            // Resolved as the saved vault would: the note holding the
            // final text when it is the edited one.
            let resolved = if own {
                notes(vec![note(1, "", "t", &text)]).resolve(0, link).map(|(to, f)| (to, f.is_some()))
            } else {
                n.resolve(0, link).map(|(to, f)| (to, f.is_some()))
            };
            prop_assert_eq!(resolved, Ok((0, true)), "{:?}", link);
        }

    }
}
