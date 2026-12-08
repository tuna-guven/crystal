//! The search panel (decisions 0087, 0092): `search` alone, at the
//! bottom of the shell like the question panel, growing upward with its
//! results up to the full screen. Three fields, Text, Tags and Linked
//! (Tab moves between them); a note must match every field filled in,
//! found again on every change.
//!
//! ```text
//! ────────────────────────────────────────────
//!  Search
//!  ❯ Text    release█
//!    Tags    work
//!    Linked  roadmap
//! ────────────────────────────────────────────
//!  ❯ work/q1-plan · markdown
//!      the release roadmap for Q1 is
//! ────────────────────────────────────────────
//!  ↑/↓ choose · Enter opens or picks · Tab field · Esc back
//! ```
//!
//! One field alone behaves as its kind always did: Text lists notes and
//! their matching lines; Tags the tags holding it and, once it names one,
//! that tag's notes; Linked the names holding it and, once it names one
//! note, that note's links both ways. With several fields filled in, a
//! Tags or Linked field being typed in that names no tag or note yet
//! lists the ones holding it. Enter on a note opens it in the editor; on
//! a tag or a name it fills that field. Terminal-free, like the pager:
//! keys go in (`key`), rows come out (`height`, `draw`). Each field is
//! the shell's fixed-size zeroizing `Line`, and the rows hold note
//! numbers, tag numbers and byte ranges, never note text: names and lines
//! are cut from the notes, sanitized, only while drawing. Dropping the
//! panel (a lock does) wipes the fields.

use crate::md::render::shown;
use crate::md::safe::sanitize;
use crate::notes::index::{Found, Notes, TagEntry};
use crate::notes::search::{self, Filter, Kind, Needle, Snip};
use crate::screens::shell::PASTE_CUT;
use crate::screens::shell::keys::{Key, one_line};
use crate::screens::shell::line::Line;
use crate::ui::grid::{Color, Grid, Mods, Style};
use crate::ui::layout::Rect;

/// Text starts one column in.
const INDENT: u16 = 1;
/// A matching line, under its note's name.
const SNIP_INDENT: &str = "    ";
/// A field's `❯ `, its name and the spaces after it: `❯ Linked  `.
const FIELD_START: u16 = 10;
/// The rows besides the results: a rule, the title, three fields and a
/// rule above them; a rule and the keys below.
const FRAME_ROWS: u16 = 8;

const TITLE_STYLE: Style = Style::PLAIN.mods(Mods::BOLD);
const LABEL_STYLE: Style = Style::PLAIN.mods(Mods::DIM);
const ACTIVE_LABEL_STYLE: Style = Style::PLAIN.mods(Mods::BOLD);
const PROMPT_STYLE: Style = Style::PLAIN.fg(Color::Cyan).mods(Mods::BOLD);
const RULE_STYLE: Style = Style::PLAIN.mods(Mods::DIM);
const NAME_STYLE: Style = Style::PLAIN.fg(Color::Cyan);
const SELECTED_STYLE: Style = Style::PLAIN.fg(Color::Cyan).mods(Mods::BOLD);
/// The match in a line: no color, so it reads on light and dark themes.
const MATCH_STYLE: Style = Style::PLAIN.mods(Mods::BOLD.union(Mods::UNDERLINED));
const HEADING_STYLE: Style = Style::PLAIN.mods(Mods::BOLD);
const QUIET: Style = Style::PLAIN.mods(Mods::DIM);

const KEYS: &str = "↑/↓ choose · Enter opens or picks · Tab field · Esc back";
const HINT: &str = "Type to search names and note text.";
const NO_TAG: &str = "No such tag.";
const NO_NOTE: &str = "No note with that name.";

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
    /// Tag number `i` of `Notes::tags`: Enter puts it into Tags.
    Tag(usize),
    /// A note's name: Enter puts it into Linked.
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
    /// Text, Tags and Linked, in the order of `Kind::ALL`.
    fields: [Line; 3],
    /// The field typed in.
    focus: Kind,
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

/// Where a kind's field is in `Screen::fields`.
fn slot(kind: Kind) -> usize {
    match kind {
        Kind::Text => 0,
        Kind::Tags => 1,
        Kind::Linked => 2,
    }
}

impl Screen {
    /// Empty fields, Text typed in.
    pub fn new() -> Self {
        let mut screen = Self {
            fields: [Line::new(), Line::new(), Line::new()],
            focus: Kind::Text,
            rows: Vec::new(),
            selected: 0,
            top: 0,
            page: 1,
            notice: None,
        };
        screen.rows.push(Row::Quiet(HINT));
        screen
    }

    pub fn key(&mut self, key: Key, notes: &Notes) -> Action {
        // No mouse here: a report still on its way changes nothing.
        if matches!(key, Key::Mouse { .. } | Key::Theme { .. }) {
            return Action::Stay;
        }
        self.notice = None;
        let mut changed = true;
        let field = &mut self.fields[slot(self.focus)];
        match key.without_shift() {
            Key::Char(c) => {
                let mut buf = [0u8; 4];
                field.insert(c.encode_utf8(&mut buf));
            }
            Key::Paste { text, cut, cleaned } => {
                let fits = field.insert(&one_line(&text));
                if cut || !fits {
                    self.notice = Some(PASTE_CUT);
                } else if cleaned && !text.is_empty() {
                    self.notice = Some(crate::screens::editor::PASTE_CLEANED);
                }
            }
            Key::Backspace => field.backspace(),
            Key::Delete | Key::Ctrl('d') => field.delete(),
            Key::Ctrl('u') => field.kill_before(),
            Key::Ctrl('k') => field.kill_after(),
            Key::Ctrl('w') => field.kill_word(),
            // The field typed in decides what an unknown tag or name
            // lists, so moving finds again.
            Key::Tab => self.focus = next_kind(self.focus, 1),
            Key::BackTab => self.focus = next_kind(self.focus, Kind::ALL.len() - 1),
            Key::Enter => return self.enter(notes),
            Key::Esc | Key::Ctrl('c' | 'q') => return Action::Close,
            other => {
                changed = false;
                match other {
                    Key::Left => field.left(),
                    Key::Right => field.right(),
                    Key::Home | Key::Ctrl('a') => field.home(),
                    Key::End | Key::Ctrl('e') => field.end(),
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

    /// Enter: a note opens; a tag fills Tags, a name fills Linked.
    fn enter(&mut self, notes: &Notes) -> Action {
        match self.rows.get(self.selected) {
            // Rows name notes as they were when found; nothing saves while
            // the panel is open, but a row past the end is never used.
            Some(Row::Note(note) | Row::Name(note)) if *note >= notes.len() => {
                return Action::Stay;
            }
            Some(Row::Note(note)) => return Action::Edit(*note),
            Some(Row::Tag(i)) => {
                if let Some(tag) = notes.tags().get(*i) {
                    self.fields[slot(Kind::Tags)].set(&tag.shown);
                }
            }
            Some(Row::Name(note)) => {
                self.fields[slot(Kind::Linked)].set(shown(notes.name(*note)).0);
            }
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

    /// Finds the results again, for the fields as they are now; the first
    /// note (or tag or name) selected.
    fn find(&mut self, notes: &Notes) {
        let mut rows = std::mem::take(&mut self.rows);
        rows.clear();
        let text = self.fields[slot(Kind::Text)].as_str().trim();
        let tags = self.fields[slot(Kind::Tags)].as_str().trim();
        let tag = tags.strip_prefix('#').unwrap_or(tags);
        let name = self.fields[slot(Kind::Linked)].as_str().trim();
        let filled = [text, tag, name].iter().filter(|f| !f.is_empty()).count();
        // Where the first selectable row is looked for from.
        let first = match (filled, self.focus) {
            (0, Kind::Text) => {
                rows.push(Row::Quiet(HINT));
                0
            }
            (0, Kind::Tags) => find_tags(&mut rows, notes, ""),
            (0, Kind::Linked) => find_linked(&mut rows, notes, ""),
            (1, _) if !tag.is_empty() => find_tags(&mut rows, notes, tag),
            (1, _) if !name.is_empty() => find_linked(&mut rows, notes, name),
            _ => find_all(&mut rows, notes, self.focus, text, tag, name),
        };
        self.selected = (first..rows.len())
            .chain(0..first)
            .find(|&i| rows[i].selectable())
            .unwrap_or(0);
        self.rows = rows;
        self.top = 0;
    }

    /// The rows the panel takes on a screen `height` rows high: its frame
    /// and every row of results, up to the whole screen.
    pub fn height(&self, height: u16) -> u16 {
        let results = u16::try_from(self.rows.len().max(1)).unwrap_or(u16::MAX);
        FRAME_ROWS.saturating_add(results).min(height)
    }

    /// Draws the panel into `area`, the bottom rows of the screen
    /// (`height` of them). With no room for its frame and one row of
    /// results, only the field typed in and the results show.
    pub fn draw(&mut self, grid: &mut Grid, area: Rect, notes: &Notes) {
        let (width, height) = (area.width, area.height);
        if width <= INDENT || height == 0 {
            return;
        }
        let left = area.x + INDENT;
        let room = width - INDENT;
        let full = height > FRAME_ROWS;
        let mut y = area.y;
        if full {
            rule(grid, area.x, y, width);
            grid.put_str(left, y + 1, "Search", TITLE_STYLE, room);
            y += 2;
            for kind in Kind::ALL {
                self.draw_field(grid, kind, left, y, room);
                y += 1;
            }
            rule(grid, area.x, y, width);
            y += 1;
        } else {
            self.draw_field(grid, self.focus, left, y, room);
            y += 1;
        }
        let bottom = if full {
            area.bottom() - 2
        } else {
            area.bottom()
        };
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
                self.draw_row(grid, notes, &tags, row, Rect::new(left, y, room, 1));
            }
        }
        if full {
            rule(grid, area.x, bottom, width);
            let (text, style) = match self.notice {
                Some(notice) => (notice, Style::PLAIN),
                None => (KEYS, QUIET),
            };
            grid.put_str(left, bottom + 1, text, style, room);
        }
    }

    /// A field: its name, then what was typed; the field typed in marked
    /// `❯`, with the cursor.
    fn draw_field(&self, grid: &mut Grid, kind: Kind, x: u16, y: u16, room: u16) {
        let focused = kind == self.focus;
        let (mark, style) = if focused {
            ("❯ ", ACTIVE_LABEL_STYLE)
        } else {
            ("  ", LABEL_STYLE)
        };
        let used = grid.put_str(x, y, mark, PROMPT_STYLE, room);
        grid.put_str(x + used, y, kind.label(), style, room - used);
        let start = FIELD_START.min(room);
        let field = &self.fields[slot(kind)];
        if focused {
            field.draw(grid, x + start, y, room - start);
        } else {
            grid.put_str(x + start, y, field.as_str(), Style::PLAIN, room - start);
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

    /// Result `row` on the one-row `line`.
    fn draw_row(&self, grid: &mut Grid, notes: &Notes, tags: &[&TagEntry], row: usize, line: Rect) {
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
        let (mut x, y) = (line.x, line.y);
        // `own`: Crystal's own words, drawn as they are; note text is
        // sanitized.
        let mut put = |grid: &mut Grid, text: &str, style: Style, own: bool| {
            let max = line.right().saturating_sub(x);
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

/// The tags holding `query` (without `#`), each a row to pick.
fn tag_rows(rows: &mut Vec<Row>, notes: &Notes, query: &str) {
    let needle = Needle::new(query);
    for (i, tag) in notes.tags().iter().enumerate() {
        if needle.find(&tag.shown).is_some() {
            rows.push(Row::Tag(i));
        }
    }
}

/// The names holding `query`, each a row to pick, or a remark that
/// there are none.
fn name_rows(rows: &mut Vec<Row>, notes: &Notes, query: &str) {
    let names = search::names(notes, &Needle::new(query));
    if names.is_empty() {
        rows.push(Row::Quiet(NO_NOTE));
    }
    rows.extend(names.into_iter().map(Row::Name));
}

/// Tags alone: the tags holding the query; when it names a tag, its
/// notes below them, selected first.
fn find_tags(rows: &mut Vec<Row>, notes: &Notes, query: &str) -> usize {
    let query = query.strip_prefix('#').unwrap_or(query);
    tag_rows(rows, notes, query);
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
                NO_TAG
            }));
        }
        return 0;
    }
    let first = rows.len();
    rows.push(Row::Heading("Notes with this tag", tagged.len()));
    rows.extend(tagged.into_iter().map(Row::Note));
    first
}

/// Linked alone: the names holding the query; when it names one note,
/// that note and its links both ways, the first linked note selected.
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
        name_rows(rows, notes, query);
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

/// Text alone, or several fields (decision 0092): every note matching
/// all the fields filled in, by shown name, with its matching lines when
/// Text is. While the field typed in is Tags or Linked and names no tag
/// or note, the ones holding it, to pick; such a field elsewhere finds
/// nothing.
fn find_all(
    rows: &mut Vec<Row>,
    notes: &Notes,
    focus: Kind,
    text: &str,
    tag: &str,
    name: &str,
) -> usize {
    let tag_known = tag.is_empty() || !notes.tagged(tag).is_empty();
    let linked = match name {
        "" => Ok(None),
        name => match search::note_named(notes, name) {
            Found::One(note) => Ok(Some(note)),
            Found::None | Found::Ambiguous(_) => Err(()),
        },
    };
    match focus {
        Kind::Tags if !tag_known => {
            tag_rows(rows, notes, tag);
            if rows.is_empty() {
                rows.push(Row::Quiet(NO_TAG));
            }
            return 0;
        }
        Kind::Linked if linked.is_err() => {
            name_rows(rows, notes, name);
            return 0;
        }
        _ => {}
    }
    if !tag_known {
        rows.push(Row::Quiet(NO_TAG));
        return 0;
    }
    let Ok(linked) = linked else {
        rows.push(Row::Quiet(NO_NOTE));
        return 0;
    };
    let needle = Needle::new(text);
    let found = search::filtered(
        notes,
        &Filter {
            text: Some(&needle),
            tag: (!tag.is_empty()).then_some(tag),
            linked,
        },
    );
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

/// The kind `by` steps after `kind`, wrapping around.
fn next_kind(kind: Kind, by: usize) -> Kind {
    let at = Kind::ALL.iter().position(|&k| k == kind).unwrap_or(0);
    Kind::ALL[(at + by) % Kind::ALL.len()]
}

/// A rule `width` columns wide from column `x`.
fn rule(grid: &mut Grid, x: u16, y: u16, width: u16) {
    for i in 0..width {
        grid.put_str(x.saturating_add(i), y, "─", RULE_STYLE, 1);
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
mod tests;
