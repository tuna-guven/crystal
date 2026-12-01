//! The search screen (decision 0087): `search` alone, full screen. A
//! query line, the kind of search (Tab switches), and what it finds, found
//! again on every change.
//!
//! ```text
//!  Search  Text  Tags  Linked
//!  ❯ roadm█
//! ────────────────────────────────────────────
//!  ❯ work/roadmap · markdown
//!      the release roadmap for Q1 is
//!    plans/2027 · markdown
//! ────────────────────────────────────────────
//!  ↑/↓ choose · Enter opens or picks · Tab kind · Esc back
//! ```
//!
//! Enter on a note opens it in the editor; on a tag or a name it becomes
//! the query, which then lists that tag's notes or that note's links both
//! ways. Terminal-free, like the pager: keys go in (`key`), rows come out
//! (`draw`). The query is the shell's fixed-size zeroizing `Line`, and the
//! rows hold note numbers, tag numbers and byte ranges, never note text:
//! names and lines are cut from the notes, sanitized, only while drawing.
//! Dropping the screen (a lock does) wipes the query.

use crate::md::render::shown;
use crate::md::safe::sanitize;
use crate::notes::{Found, Notes, TagEntry};
use crate::search::{self, Kind, Needle, Snip};
use crate::shell::PASTE_CUT;
use crate::shell::keys::{Key, one_line};
use crate::shell::line::Line;
use crate::ui::grid::{Color, Grid, Mods, Style};

/// Text starts one column in.
const INDENT: u16 = 1;
/// A matching line, under its note's name.
const SNIP_INDENT: &str = "    ";

const TITLE_STYLE: Style = Style::PLAIN.mods(Mods::BOLD);
const KIND_STYLE: Style = Style::PLAIN.mods(Mods::DIM);
const ACTIVE_KIND_STYLE: Style = Style::PLAIN.mods(Mods::REVERSED.union(Mods::BOLD));
const PROMPT_STYLE: Style = Style::PLAIN.fg(Color::Cyan).mods(Mods::BOLD);
const RULE_STYLE: Style = Style::PLAIN.mods(Mods::DIM);
const NAME_STYLE: Style = Style::PLAIN.fg(Color::Cyan);
const SELECTED_STYLE: Style = Style::PLAIN.fg(Color::Cyan).mods(Mods::BOLD);
/// The match in a line: no color, so it reads on light and dark themes.
const MATCH_STYLE: Style = Style::PLAIN.mods(Mods::BOLD.union(Mods::UNDERLINED));
const HEADING_STYLE: Style = Style::PLAIN.mods(Mods::BOLD);
const QUIET: Style = Style::PLAIN.mods(Mods::DIM);

const KEYS: &str = "↑/↓ choose · Enter opens or picks · Tab kind · Esc back";

/// What a key did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Stay,
    /// Esc, Ctrl+C or Ctrl+Q: back to the shell.
    Close,
    /// Enter on a note: open it in the editor.
    Edit(usize),
}

/// One row of results.
#[derive(Debug, PartialEq, Eq)]
enum Row {
    /// A note: Enter opens it.
    Note(usize),
    /// A matching line of the note above it.
    Snip(usize, Snip),
    /// Tag number `i` of `Notes::tags`: Enter makes it the query.
    Tag(usize),
    /// A note's name to pick for `Linked`: Enter makes it the query.
    Name(usize),
    /// A group's title and how many notes follow.
    Heading(&'static str, usize),
    /// A dimmed remark: nothing found, more not shown.
    Quiet(&'static str),
}

impl Row {
    fn selectable(&self) -> bool {
        matches!(self, Row::Note(_) | Row::Tag(_) | Row::Name(_))
    }
}

pub struct Screen {
    kind: Kind,
    query: Line,
    rows: Vec<Row>,
    selected: usize,
    /// The first row of results shown.
    top: usize,
    /// Rows of results last drawn, for PgUp and PgDn.
    page: usize,
    /// Said in place of the key line until the next key.
    notice: Option<&'static str>,
}

impl Default for Screen {
    fn default() -> Self {
        Self::new()
    }
}

impl Screen {
    /// An empty text search.
    pub fn new() -> Self {
        let mut screen = Self {
            kind: Kind::Text,
            query: Line::new(),
            rows: Vec::new(),
            selected: 0,
            top: 0,
            page: 1,
            notice: None,
        };
        screen
            .rows
            .push(Row::Quiet("Type to search names and note text."));
        screen
    }

    pub fn key(&mut self, key: Key, notes: &Notes) -> Action {
        // No mouse here: a report still on its way changes nothing.
        if matches!(key, Key::Mouse { .. } | Key::Theme { .. }) {
            return Action::Stay;
        }
        self.notice = None;
        let mut changed = true;
        match key.without_shift() {
            Key::Char(c) => {
                let mut buf = [0u8; 4];
                self.query.insert(c.encode_utf8(&mut buf));
            }
            Key::Paste { text, cut, cleaned } => {
                let fits = self.query.insert(&one_line(&text));
                if cut || !fits {
                    self.notice = Some(PASTE_CUT);
                } else if cleaned && !text.is_empty() {
                    self.notice = Some(crate::editor::PASTE_CLEANED);
                }
            }
            Key::Backspace => self.query.backspace(),
            Key::Delete | Key::Ctrl('d') => self.query.delete(),
            Key::Ctrl('u') => self.query.kill_before(),
            Key::Ctrl('k') => self.query.kill_after(),
            Key::Ctrl('w') => self.query.kill_word(),
            Key::Tab => self.kind = next_kind(self.kind, 1),
            Key::BackTab => self.kind = next_kind(self.kind, Kind::ALL.len() - 1),
            Key::Enter => return self.enter(notes),
            Key::Esc | Key::Ctrl('c' | 'q') => return Action::Close,
            other => {
                changed = false;
                match other {
                    Key::Left => self.query.left(),
                    Key::Right => self.query.right(),
                    Key::Home | Key::Ctrl('a') => self.query.home(),
                    Key::End | Key::Ctrl('e') => self.query.end(),
                    Key::Up => self.step(false, 1),
                    Key::Down => self.step(true, 1),
                    Key::PageUp => self.step(false, self.page),
                    Key::PageDown => self.step(true, self.page),
                    _ => {}
                }
            }
        }
        if changed {
            self.find(notes);
        }
        Action::Stay
    }

    /// Enter: a note opens; a tag or a name becomes the query.
    fn enter(&mut self, notes: &Notes) -> Action {
        match self.rows.get(self.selected) {
            // Rows name notes as they were when found; nothing saves while
            // the screen is open, but a row past the end is never used.
            Some(Row::Note(note) | Row::Name(note)) if *note >= notes.len() => {
                return Action::Stay;
            }
            Some(Row::Note(note)) => return Action::Edit(*note),
            Some(Row::Tag(i)) => {
                if let Some(tag) = notes.tags().get(*i) {
                    self.query.set(&tag.shown);
                }
            }
            Some(Row::Name(note)) => self.query.set(shown(notes.name(*note)).0),
            _ => return Action::Stay,
        }
        self.find(notes);
        Action::Stay
    }

    /// Moves the selection `count` selectable rows up or down, as far as
    /// there are.
    fn step(&mut self, down: bool, count: usize) {
        for _ in 0..count.max(1) {
            let next = if down {
                (self.selected + 1..self.rows.len()).find(|&i| self.rows[i].selectable())
            } else {
                (0..self.selected)
                    .rev()
                    .find(|&i| self.rows[i].selectable())
            };
            match next {
                Some(i) => self.selected = i,
                None => break,
            }
        }
    }

    /// Finds the results again, for the query and kind as they are now;
    /// the first note (or tag or name) selected.
    fn find(&mut self, notes: &Notes) {
        let mut rows = std::mem::take(&mut self.rows);
        rows.clear();
        let query = self.query.as_str().trim();
        // Where the first selectable row is looked for from.
        let first = match self.kind {
            Kind::Text => find_text(&mut rows, notes, query),
            Kind::Tags => find_tags(&mut rows, notes, query),
            Kind::Linked => find_linked(&mut rows, notes, query),
        };
        self.selected = (first..rows.len())
            .chain(0..first)
            .find(|&i| rows[i].selectable())
            .unwrap_or(0);
        self.rows = rows;
        self.top = 0;
    }

    /// Draws the whole screen. On fewer than 5 rows only the query and
    /// the results show.
    pub fn draw(&mut self, grid: &mut Grid, notes: &Notes) {
        let area = grid.area();
        let (width, height) = (area.width, area.height);
        if width <= INDENT || height == 0 {
            return;
        }
        let room = width - INDENT;
        let full = height >= 5;
        let mut y = 0;
        if full {
            self.draw_kinds(grid, y, room);
            y += 1;
        }
        let used = grid.put_str(INDENT, y, "❯ ", PROMPT_STYLE, room);
        self.query.draw(grid, INDENT + used, y, room - used);
        y += 1;
        if full {
            rule(grid, y, width);
            y += 1;
        }
        let bottom = if full { height - 2 } else { height };
        let page = usize::from(bottom.saturating_sub(y));
        self.page = page.max(1);
        if page > 0 {
            self.scroll(page);
            // Tags are only sorted when a tag is shown.
            let tags = if self.rows.iter().any(|r| matches!(r, Row::Tag(_))) {
                notes.tags()
            } else {
                Vec::new()
            };
            for (row, y) in (self.top..self.rows.len()).zip(y..bottom) {
                self.draw_row(grid, notes, &tags, row, y, room);
            }
        }
        if full {
            rule(grid, height - 2, width);
            let (text, style) = match self.notice {
                Some(notice) => (notice, Style::PLAIN),
                None => (KEYS, QUIET),
            };
            grid.put_str(INDENT, height - 1, text, style, room);
        }
    }

    /// `Search` and the kinds, the one in use reversed.
    fn draw_kinds(&self, grid: &mut Grid, y: u16, room: u16) {
        let mut used = grid.put_str(INDENT, y, "Search ", TITLE_STYLE, room);
        for kind in Kind::ALL {
            let style = if kind == self.kind {
                ACTIVE_KIND_STYLE
            } else {
                KIND_STYLE
            };
            used += grid.put_str(INDENT + used, y, " ", Style::PLAIN, room - used);
            for part in [" ", kind.label(), " "] {
                used += grid.put_str(INDENT + used, y, part, style, room - used);
            }
        }
    }

    /// Scrolls so the selected row shows, and no rows are left empty
    /// below the last one when there are more above.
    fn scroll(&mut self, page: usize) {
        if self.selected < self.top {
            self.top = self.selected;
        } else if self.selected >= self.top + page {
            self.top = self.selected + 1 - page;
        }
        self.top = self.top.min(self.rows.len().saturating_sub(page));
    }

    fn draw_row(
        &self,
        grid: &mut Grid,
        notes: &Notes,
        tags: &[&TagEntry],
        row: usize,
        y: u16,
        room: u16,
    ) {
        let Some(this) = self.rows.get(row) else {
            return;
        };
        // As in `enter`: a note past the end is not drawn.
        if let Row::Note(note) | Row::Name(note) | Row::Snip(note, _) = this
            && *note >= notes.len()
        {
            return;
        }
        let selected = row == self.selected && this.selectable();
        let mut x = INDENT;
        // `own`: Crystal's own words, drawn as they are; note text is
        // sanitized.
        let mut put = |grid: &mut Grid, text: &str, style: Style, own: bool| {
            let max = (INDENT + room).saturating_sub(x);
            x += if own {
                grid.put_str(x, y, text, style, max)
            } else {
                put_sanitized(grid, x, y, text, style, max)
            };
        };
        put(
            grid,
            if selected { "❯ " } else { "  " },
            SELECTED_STYLE,
            true,
        );
        let name_style = if selected { SELECTED_STYLE } else { NAME_STYLE };
        match this {
            Row::Note(note) | Row::Name(note) => {
                let (name, kind) = shown(notes.name(*note));
                put(grid, name, name_style, false);
                put(grid, kind.label(), QUIET, true);
            }
            Row::Snip(note, snip) => {
                put(grid, SNIP_INDENT, Style::PLAIN, true);
                match snip {
                    Snip::Secret => put(grid, "[secret]", QUIET, true),
                    Snip::Line { shown, matched } => {
                        let body = notes.note(*note).body.as_str();
                        // The match, cut to the part shown.
                        let start = matched.start.clamp(shown.start, shown.end);
                        let end = matched.end.clamp(start, shown.end);
                        let parts = [
                            (shown.start..start, Style::PLAIN),
                            (start..end, MATCH_STYLE),
                            (end..shown.end, Style::PLAIN),
                        ];
                        for (range, style) in parts {
                            if let Some(text) = body.get(range) {
                                put(grid, text, style, false);
                            }
                        }
                    }
                }
            }
            Row::Tag(i) => {
                let Some(tag) = tags.get(*i) else {
                    return;
                };
                // A nested tag indented under its parent (LK7).
                let depth = tag.shown.matches('/').count().min(8);
                put(grid, &"                "[..depth * 2], Style::PLAIN, true);
                put(grid, "#", name_style, true);
                put(grid, &tag.shown, name_style, false);
                put(grid, "  ", Style::PLAIN, true);
                put(grid, &tag.notes.len().to_string(), QUIET, true);
            }
            Row::Heading(title, count) => {
                put(grid, title, HEADING_STYLE, true);
                put(grid, "  ", Style::PLAIN, true);
                put(grid, &count.to_string(), QUIET, true);
            }
            Row::Quiet(text) => put(grid, text, QUIET, true),
        }
    }
}

fn find_text(rows: &mut Vec<Row>, notes: &Notes, query: &str) -> usize {
    if query.is_empty() {
        rows.push(Row::Quiet("Type to search names and note text."));
        return 0;
    }
    let found = search::text(notes, &Needle::new(query));
    if found.hits.is_empty() {
        rows.push(Row::Quiet("Nothing found."));
    }
    for hit in found.hits {
        rows.push(Row::Note(hit.note));
        for snip in hit.lines {
            rows.push(Row::Snip(hit.note, snip));
        }
    }
    if found.more {
        rows.push(Row::Quiet("More not shown: narrow the search."));
    }
    0
}

/// The tags holding the query; when it names a tag, its notes below
/// them, selected first.
fn find_tags(rows: &mut Vec<Row>, notes: &Notes, query: &str) -> usize {
    let query = query.strip_prefix('#').unwrap_or(query);
    let needle = Needle::new(query);
    for (i, tag) in notes.tags().iter().enumerate() {
        if needle.find(&tag.shown).is_some() {
            rows.push(Row::Tag(i));
        }
    }
    let tagged = if query.is_empty() {
        Vec::new()
    } else {
        search::tagged(notes, query)
    };
    if tagged.is_empty() {
        if rows.is_empty() {
            rows.push(Row::Quiet(if notes.tags().is_empty() {
                "No tags yet."
            } else {
                "No such tag."
            }));
        }
        return 0;
    }
    let first = rows.len();
    rows.push(Row::Heading("Notes with this tag", tagged.len()));
    rows.extend(tagged.into_iter().map(Row::Note));
    first
}

/// The names holding the query; when it names one note, that note and
/// its links both ways, the first linked note selected.
fn find_linked(rows: &mut Vec<Row>, notes: &Notes, query: &str) -> usize {
    let note = if query.is_empty() {
        None
    } else {
        match search::note_named(notes, query) {
            Found::One(note) => Some(note),
            Found::None | Found::Ambiguous(_) => None,
        }
    };
    let Some(note) = note else {
        let names = search::names(notes, &Needle::new(query));
        if names.is_empty() {
            rows.push(Row::Quiet("No note with that name."));
        }
        rows.extend(names.into_iter().map(Row::Name));
        return 0;
    };
    let linked = search::linked(notes, note);
    rows.push(Row::Note(note));
    for (title, list) in [("Outgoing links", linked.to), ("Backlinks", linked.from)] {
        rows.push(Row::Heading(title, list.len()));
        if list.is_empty() {
            rows.push(Row::Quiet("none"));
        }
        rows.extend(list.into_iter().map(Row::Note));
    }
    1
}

/// The kind `by` steps after `kind`, wrapping around.
fn next_kind(kind: Kind, by: usize) -> Kind {
    let at = Kind::ALL.iter().position(|&k| k == kind).unwrap_or(0);
    Kind::ALL[(at + by) % Kind::ALL.len()]
}

fn rule(grid: &mut Grid, y: u16, width: u16) {
    for x in 0..width {
        grid.put_str(x, y, "─", RULE_STYLE, 1);
    }
}

/// Note text, sanitized (`md::safe`): a control or hiding character
/// spelled out and dimmed, never raw. Returns the columns used.
fn put_sanitized(grid: &mut Grid, x: u16, y: u16, raw: &str, style: Style, max: u16) -> u16 {
    let safe = sanitize(raw);
    let mut used = 0;
    for span in safe.spans(style) {
        used += grid.put_str(x.saturating_add(used), y, span.text, span.style, max - used);
    }
    used
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::tests::{note, notes, sample};

    fn typed(screen: &mut Screen, n: &Notes, text: &str) {
        for c in text.chars() {
            screen.key(Key::Char(c), n);
        }
    }

    fn rows(screen: &mut Screen, n: &Notes, width: u16, height: u16) -> Vec<String> {
        let mut grid = Grid::new(width, height);
        screen.draw(&mut grid, n);
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| grid.cell(x, y).unwrap().symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect()
    }

    #[test]
    fn text_search_draws_names_and_lines() {
        let n = sample();
        let mut s = Screen::new();
        assert_eq!(
            rows(&mut s, &n, 60, 6),
            [
                " Search   Text   Tags   Linked",
                " ❯",
                &"─".repeat(60),
                "   Type to search names and note text.",
                &"─".repeat(60),
                " ↑/↓ choose · Enter opens or picks · Tab kind · Esc back",
            ]
        );
        typed(&mut s, &n, "IDEAS");
        assert_eq!(
            rows(&mut s, &n, 60, 12)[1..10],
            [
                " ❯ IDEAS",
                &"─".repeat(60),
                " ❯ work/projects/Roadmap · markdown",
                "       See [[ideas]].",
                "   ideas · markdown",
                "   home/ideas · markdown",
                "       Other ideas, #Home.",
                "",
                "",
            ]
        );
        // The match is marked, the rest of the line plain.
        let mut grid = Grid::new(60, 12);
        s.draw(&mut grid, &n);
        assert_eq!(grid.cell(13, 4).unwrap().style(), MATCH_STYLE);
        assert_eq!(grid.cell(12, 4).unwrap().style(), Style::PLAIN);
        typed(&mut s, &n, "zzz");
        assert_eq!(rows(&mut s, &n, 60, 12)[3], "   Nothing found.");
    }

    #[test]
    fn arrows_choose_and_enter_opens() {
        let n = sample();
        let mut s = Screen::new();
        typed(&mut s, &n, "ideas");
        assert_eq!(s.key(Key::Up, &n), Action::Stay, "no wrapping");
        assert_eq!(s.key(Key::Enter, &n), Action::Edit(0));
        s.key(Key::Down, &n);
        assert_eq!(s.key(Key::Enter, &n), Action::Edit(2), "lines are skipped");
        s.key(Key::Down, &n);
        s.key(Key::Down, &n);
        assert_eq!(s.key(Key::Enter, &n), Action::Edit(3), "no wrapping");
        // PgUp moves by the rows last drawn.
        rows(&mut s, &n, 60, 12);
        s.key(Key::PageUp, &n);
        assert_eq!(s.key(Key::Enter, &n), Action::Edit(0));
        for close in [Key::Esc, Key::Ctrl('c'), Key::Ctrl('q')] {
            assert_eq!(s.key(close, &n), Action::Close);
        }
        // Editing the query keeps it and finds again.
        s.key(Key::Backspace, &n);
        assert_eq!(s.query.as_str(), "idea");
        s.key(Key::Ctrl('u'), &n);
        assert!(s.query.as_str().is_empty());
        assert_eq!(s.key(Key::Enter, &n), Action::Stay, "nothing to open");
    }

    #[test]
    fn tags_pick_then_list_notes() {
        let n = sample();
        let mut s = Screen::new();
        s.key(Key::Tab, &n);
        assert_eq!(s.kind, Kind::Tags);
        let shown = rows(&mut s, &n, 60, 12);
        assert_eq!(
            shown[3..8],
            [
                " ❯ #crystal  1",
                "   #Home  1",
                "   #idea  1",
                "     #idea/sub  1",
                "   #Work  2"
            ]
        );
        typed(&mut s, &n, "#wo");
        assert_eq!(rows(&mut s, &n, 60, 12)[3..5], [" ❯ #Work  2", ""]);
        // Enter on a tag: it becomes the query, its notes listed and the
        // first selected.
        assert_eq!(s.key(Key::Enter, &n), Action::Stay);
        assert_eq!(s.query.as_str(), "Work");
        assert_eq!(
            rows(&mut s, &n, 60, 12)[3..7],
            [
                "   #Work  2",
                "   Notes with this tag  2",
                " ❯ work/meeting 2026-11-07 · markdown",
                "   work/projects/Roadmap · markdown",
            ]
        );
        assert_eq!(s.key(Key::Enter, &n), Action::Edit(1));
        typed(&mut s, &n, "x");
        assert_eq!(rows(&mut s, &n, 60, 12)[3], "   No such tag.");
    }

    #[test]
    fn linked_shows_both_ways() {
        let n = notes(vec![
            note(1, "", "hub", "[[a]] [b](b.md) [[gone]]"),
            note(2, "", "a", "[[hub]]"),
            note(3, "", "b", ""),
            note(4, "x", "c", "[back](../hub.md)"),
        ]);
        let mut s = Screen::new();
        s.key(Key::BackTab, &n);
        assert_eq!(s.kind, Kind::Linked);
        typed(&mut s, &n, "h");
        assert_eq!(rows(&mut s, &n, 60, 12)[3], " ❯ hub · markdown");
        s.key(Key::Enter, &n);
        assert_eq!(s.query.as_str(), "hub");
        assert_eq!(
            rows(&mut s, &n, 60, 12)[3..10],
            [
                "   hub · markdown",
                "   Outgoing links  2",
                " ❯ a · markdown",
                "   b · markdown",
                "   Backlinks  2",
                "   a · markdown",
                "   x/c · markdown",
            ]
        );
        s.key(Key::Ctrl('u'), &n);
        typed(&mut s, &n, "b");
        let shown = rows(&mut s, &n, 60, 12);
        assert_eq!(shown[5..7], ["   none", "   Backlinks  1"]);
        typed(&mut s, &n, "zz");
        assert_eq!(rows(&mut s, &n, 60, 12)[3], "   No note with that name.");
    }

    /// The selected row stays on screen; a short screen keeps the query
    /// and results, a tiny one draws nothing outside the grid.
    #[test]
    fn scrolls_and_fits_small_screens() {
        let many: Vec<_> = (0..30u8)
            .map(|i| note(i, "", &format!("n{i:02}"), "word"))
            .collect();
        let n = notes(many);
        let mut s = Screen::new();
        typed(&mut s, &n, "word");
        for _ in 0..20 {
            s.key(Key::Down, &n);
        }
        let shown = rows(&mut s, &n, 40, 10);
        assert!(shown.iter().any(|r| r == " ❯ n20 · markdown"), "{shown:?}");
        s.key(Key::PageDown, &n);
        s.key(Key::PageDown, &n);
        let shown = rows(&mut s, &n, 40, 10);
        assert!(shown.iter().any(|r| r == " ❯ n29 · markdown"), "{shown:?}");
        assert_eq!(
            rows(&mut s, &n, 40, 3)[0],
            " ❯ word",
            "no title, rules or keys"
        );
        for (w, h) in [(0, 0), (1, 5), (2, 1), (5, 5)] {
            rows(&mut s, &n, w, h);
        }
    }

    /// Names, tags and lines with control characters are spelled out,
    /// never drawn raw; a paste is one line, a long one is cut and said.
    #[test]
    fn note_text_is_sanitized() {
        let n = notes(vec![note(
            1,
            "",
            "a\u{1b}[2Jb",
            "#t\u{202e}x hit \u{1b}]0;x\u{7} here",
        )]);
        let mut s = Screen::new();
        typed(&mut s, &n, "hit");
        let shown = rows(&mut s, &n, 80, 8).concat();
        assert!(!shown.contains('\u{1b}') && !shown.contains('\u{7}'));
        assert!(shown.contains("a<U+001B>[2Jb"), "{shown}");
        assert!(shown.contains("<U+001B>]0;x<U+0007> here"), "{shown}");
        let paste = |text: &str| Key::Paste {
            text: zeroize::Zeroizing::new(text.to_owned()),
            cut: false,
            cleaned: false,
        };
        s.key(Key::Ctrl('u'), &n);
        s.key(paste("hit\nhere"), &n);
        assert_eq!(s.query.as_str(), "hit here");
        s.key(paste(&"x".repeat(5000)), &n);
        assert_eq!(s.notice, Some(PASTE_CUT));
        assert_eq!(rows(&mut s, &n, 80, 8)[7], format!(" {PASTE_CUT}"));
        s.key(Key::Left, &n);
        assert_eq!(s.notice, None, "until the next key");
    }
}
