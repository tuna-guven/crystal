//! The block menu (decision 0085, steps BM0 to BM13): a right click in
//! live mode opens a menu of Markdown blocks, and choosing one inserts
//! it (`place` says where). Terminal-free, like the `[[` list: keys and
//! the mouse's hits in, an `Action` out; the view draws it.
//!
//! Two levels. The main entries are Heading, List and Callout, each with
//! a submenu; Table, with a grid to pick its size, as in Word (steps TF7
//! to TF10); and Quote, Code block, Math block and Divider, each a block.
//! ↑/↓ or j/k move the highlight (wrapping), → or Enter opens a submenu
//! or the grid and enters it, ← leaves it, Enter on a block inserts it,
//! Esc closes; any other key closes the menu and goes on
//! (`Action::Pass`). In the grid the arrows (and j/k) change the size,
//! from 1 × 1 to `GRID` × `GRID`, ← at one column leaves it, Enter
//! inserts. With the mouse, moving over a main entry highlights it and
//! shows its submenu or grid, moving over a submenu entry highlights it,
//! over a grid's cell picks the size up to it; a click on a block or a
//! grid's cell inserts it, a click on a main entry with a submenu or a
//! grid opens it, a click anywhere else closes the menu, and a right
//! click elsewhere closes it and goes on (the caller opens it there).
//!
//! Everything here is fixed text: labels, descriptions, the blocks'
//! Markdown and a table's pipes, spaces and dashes made from its size.
//! No note text is ever in the menu.

pub mod place;

use crate::screens::shell::keys::{Key, MouseEvent};

/// A block the menu inserts: its Markdown, and where the cursor goes in
/// it (a byte offset on a char boundary, at most its length).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    pub text: &'static str,
    pub cursor: usize,
}

/// How an entry is drawn, so it shows what it makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sample {
    Plain,
    /// In a heading's style of this level (1 to 6).
    Heading(u8),
    /// On a callout's tint, its icon first: the type's name, one of
    /// `md::callout::TYPES`.
    Callout(&'static str),
}

/// What choosing an entry does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Block(Block),
    Sub(&'static [Entry]),
    /// A grid to pick a table's size on (`table`).
    Grid,
}

/// The grid's columns and rows (below the header): the largest table it
/// makes.
pub const GRID: usize = 6;

/// An empty table of `columns` and `rows` below its header, and where the
/// cursor goes: in its first cell, between its spaces. Each cell `  |`,
/// the `|---|` line ` --- |` each; pipes, spaces, dashes and line breaks
/// only, sized first.
pub fn table(columns: usize, rows: usize) -> (String, usize) {
    let row = 1 + 3 * columns;
    let mut text = String::with_capacity(row * (1 + rows) + (1 + 6 * columns) + 1 + rows);
    let empty_row = |text: &mut String| {
        text.push('|');
        for _ in 0..columns {
            text.push_str("  |");
        }
    };
    empty_row(&mut text);
    text.push_str("\n|");
    for _ in 0..columns {
        text.push_str(" --- |");
    }
    for _ in 0..rows {
        text.push('\n');
        empty_row(&mut text);
    }
    (text, 2)
}

/// One entry: its label, a short description shown under the menu while
/// it is highlighted, its look, and what it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub label: &'static str,
    pub description: &'static str,
    pub sample: Sample,
    pub kind: Kind,
}

/// A block entry, its cursor at the block's end unless said otherwise.
const fn block(label: &'static str, description: &'static str, text: &'static str) -> Entry {
    block_at(label, description, text, text.len(), Sample::Plain)
}

const fn block_at(
    label: &'static str,
    description: &'static str,
    text: &'static str,
    cursor: usize,
    sample: Sample,
) -> Entry {
    Entry {
        label,
        description,
        sample,
        kind: Kind::Block(Block { text, cursor }),
    }
}

const fn heading(level: u8, label: &'static str, description: &'static str) -> Entry {
    // `level` hashes and a space.
    let text = match level {
        1 => "# ",
        2 => "## ",
        3 => "### ",
        4 => "#### ",
        5 => "##### ",
        _ => "###### ",
    };
    block_at(label, description, text, text.len(), Sample::Heading(level))
}

/// A callout of type `name`: its title line, and the cursor on its body's
/// line, after `> `.
const fn callout(
    name: &'static str,
    label: &'static str,
    description: &'static str,
    text: &'static str,
) -> Entry {
    block_at(label, description, text, text.len(), Sample::Callout(name))
}

const HEADINGS: [Entry; 6] = [
    heading(1, "H1 heading", "The note's title: the largest heading."),
    heading(2, "H2 heading", "A main section of the note."),
    heading(3, "H3 heading", "A part of a section."),
    heading(4, "H4 heading", "A smaller part."),
    heading(5, "H5 heading", "A minor heading."),
    heading(6, "H6 heading", "The smallest heading."),
];

const LISTS: [Entry; 3] = [
    block("Bulleted list", "Items in no particular order.", "- "),
    block("Numbered list", "Steps or items in order.", "1. "),
    block("Task list", "Items with a box to tick off.", "- [ ] "),
];

/// Obsidian's types without their aliases, and Crystal's secret (MD11).
const CALLOUTS: [Entry; 14] = [
    callout("note", "Note", "Something worth noting.", "> [!note]\n> "),
    callout(
        "abstract",
        "Abstract",
        "A summary: the short version.",
        "> [!abstract]\n> ",
    ),
    callout("info", "Info", "Background information.", "> [!info]\n> "),
    callout("todo", "Todo", "Something still to do.", "> [!todo]\n> "),
    callout("tip", "Tip", "A hint, or a better way.", "> [!tip]\n> "),
    callout(
        "success",
        "Success",
        "Something that worked or is done.",
        "> [!success]\n> ",
    ),
    callout(
        "question",
        "Question",
        "An open question, or an FAQ.",
        "> [!question]\n> ",
    ),
    callout(
        "warning",
        "Warning",
        "A caution the reader must not miss.",
        "> [!warning]\n> ",
    ),
    callout(
        "failure",
        "Failure",
        "Something that failed or is missing.",
        "> [!failure]\n> ",
    ),
    callout(
        "danger",
        "Danger",
        "A serious risk, or an error.",
        "> [!danger]\n> ",
    ),
    callout("bug", "Bug", "A known bug.", "> [!bug]\n> "),
    callout(
        "example",
        "Example",
        "An example of what is meant.",
        "> [!example]\n> ",
    ),
    callout(
        "quote",
        "Quote",
        "A quotation, with its source.",
        "> [!quote]\n> ",
    ),
    callout(
        "secret",
        "Secret",
        "Its body stays hidden on screen until clicked.",
        "> [!secret]\n> ",
    ),
];

/// The main menu, in order.
pub const MAIN: [Entry; 8] = [
    Entry {
        label: "Heading",
        description: "A section title, six levels deep.",
        sample: Sample::Plain,
        kind: Kind::Sub(&HEADINGS),
    },
    Entry {
        label: "List",
        description: "Bulleted, numbered or task items.",
        sample: Sample::Plain,
        kind: Kind::Sub(&LISTS),
    },
    // Empty cells, the cursor in the first: live mode boxes it at once.
    Entry {
        label: "Table",
        description: "Pick its size: columns by rows, with a header above them.",
        sample: Sample::Plain,
        kind: Kind::Grid,
    },
    Entry {
        label: "Callout",
        description: "A tinted box that makes a note stand out.",
        sample: Sample::Plain,
        kind: Kind::Sub(&CALLOUTS),
    },
    block("Quote", "Quoted text, set off by a bar.", "> "),
    // The cursor between the fences.
    block_at(
        "Code block",
        "Code in a gray box, drawn as written.",
        "```\n\n```",
        4,
        Sample::Plain,
    ),
    block_at(
        "Math block",
        "A LaTeX formula on its own lines.",
        "$$\n\n$$",
        3,
        Sample::Plain,
    ),
    block("Divider", "A horizontal line between parts.", "---"),
];

/// Where the mouse is over the menu, as the view drew it: a main entry or
/// an entry of the submenu shown, by index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Main(usize),
    Sub(usize),
    /// A grid's cell: its column and row, from 0.
    Grid(usize, usize),
}

/// What the editor does after a key or a mouse event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// The menu stays open.
    Stay,
    /// Insert this block (the menu closes).
    Insert(Block),
    /// Insert an empty table of this size (`table`; the menu closes).
    Table { columns: usize, rows: usize },
    /// The menu closes; the event is used up.
    Close,
    /// The menu closes; the event goes on as if it had not been open.
    Pass,
}

/// The open menu. Only indexes into the fixed entries and a cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
    /// The cell clicked: the main box opens there.
    pub at: (u16, u16),
    /// The highlighted main entry, an index into `MAIN`.
    pub main: usize,
    /// The main entry's submenu is shown.
    pub open: bool,
    /// The highlighted submenu entry; keys move in the submenu while it
    /// is `Some`.
    pub sub: Option<usize>,
    /// The size picked on the grid shown, columns and rows, each from 1
    /// to `GRID`; keys change it while it is `Some`.
    pub grid: Option<(usize, usize)>,
}

impl Menu {
    /// The menu opened at `at`, its first entry highlighted.
    pub fn new(at: (u16, u16)) -> Self {
        Self {
            at,
            main: 0,
            open: false,
            sub: None,
            grid: None,
        }
    }

    /// Whether the main entry's grid is shown.
    pub fn grid_shown(&self) -> bool {
        self.open && MAIN.get(self.main).is_some_and(|e| e.kind == Kind::Grid)
    }

    /// The submenu shown, if any.
    pub fn submenu(&self) -> Option<&'static [Entry]> {
        match MAIN.get(self.main)?.kind {
            Kind::Sub(entries) if self.open => Some(entries),
            _ => None,
        }
    }

    /// The entry whose description is shown: the submenu's highlighted
    /// one, else the main menu's.
    pub fn described(&self) -> &'static Entry {
        self.sub
            .zip(self.submenu())
            .and_then(|(i, entries)| entries.get(i))
            .unwrap_or(&MAIN[self.main.min(MAIN.len() - 1)])
    }

    pub fn key(&mut self, key: &Key) -> Action {
        if let Some((columns, rows)) = self.grid {
            return self.grid_key(key, columns, rows);
        }
        match key {
            Key::Up | Key::Char('k') => self.step(false),
            Key::Down | Key::Char('j') => self.step(true),
            Key::Right => {
                self.enter();
            }
            Key::Left => {
                self.open = false;
                self.sub = None;
                self.grid = None;
            }
            Key::Enter => match self.sub.zip(self.submenu()) {
                Some((i, entries)) => return chosen(entries.get(i)),
                None if self.enter() => {}
                None => return chosen(MAIN.get(self.main)),
            },
            Key::Esc => return Action::Close,
            _ => return Action::Pass,
        }
        Action::Stay
    }

    /// A key in the grid, the size picked `columns` by `rows`.
    fn grid_key(&mut self, key: &Key, columns: usize, rows: usize) -> Action {
        let size = match key {
            Key::Up | Key::Char('k') => (columns, rows.saturating_sub(1).max(1)),
            Key::Down | Key::Char('j') => (columns, (rows + 1).min(GRID)),
            Key::Right => ((columns + 1).min(GRID), rows),
            // At one column, back to the main menu.
            Key::Left if columns == 1 => {
                self.open = false;
                self.grid = None;
                return Action::Stay;
            }
            Key::Left => (columns - 1, rows),
            Key::Enter => return Action::Table { columns, rows },
            Key::Esc => return Action::Close,
            _ => return Action::Pass,
        };
        self.grid = Some(size);
        Action::Stay
    }

    /// The mouse: `hit` is where it is over the menu (`None` off it).
    pub fn mouse(&mut self, event: MouseEvent, hit: Option<Hit>) -> Action {
        let hit = hit.filter(|&hit| self.has(hit));
        match (event, hit) {
            (MouseEvent::Move, Some(Hit::Main(i))) => {
                if i != self.main || self.sub.is_some() || self.grid.is_some() {
                    self.main = i;
                    self.sub = None;
                    self.grid = None;
                }
                self.open = opens(i);
            }
            (MouseEvent::Move, Some(Hit::Sub(i))) => self.sub = Some(i),
            (MouseEvent::Move, Some(Hit::Grid(c, r))) => self.grid = Some((c + 1, r + 1)),
            (MouseEvent::Press, Some(Hit::Main(i))) => {
                self.main = i;
                self.sub = None;
                self.grid = None;
                self.open = opens(i);
                if !self.open {
                    return chosen(MAIN.get(i));
                }
            }
            (MouseEvent::Press, Some(Hit::Sub(i))) => {
                return chosen(self.submenu().and_then(|entries| entries.get(i)));
            }
            (MouseEvent::Press, Some(Hit::Grid(c, r))) => {
                return Action::Table {
                    columns: c + 1,
                    rows: r + 1,
                };
            }
            (MouseEvent::Press, None) => return Action::Close,
            (MouseEvent::RightPress, None) => return Action::Pass,
            // Moving off it, the wheel, a drag or a release, a right
            // click on it: nothing changes.
            _ => {}
        }
        Action::Stay
    }

    /// Whether `hit` names an entry shown.
    fn has(&self, hit: Hit) -> bool {
        match hit {
            Hit::Main(i) => i < MAIN.len(),
            Hit::Sub(i) => self.submenu().is_some_and(|entries| i < entries.len()),
            Hit::Grid(c, r) => self.grid_shown() && c < GRID && r < GRID,
        }
    }

    /// Moves the highlight of the menu the keys are in, wrapping; in the
    /// main menu a shown submenu closes, as the highlight left its entry.
    fn step(&mut self, down: bool) {
        let next = |i: usize, len: usize| {
            if down {
                (i + 1) % len
            } else {
                (i + len - 1) % len
            }
        };
        match self.sub.zip(self.submenu()) {
            Some((i, entries)) => self.sub = Some(next(i, entries.len())),
            None => {
                self.main = next(self.main, MAIN.len());
                self.open = false;
                self.sub = None;
                self.grid = None;
            }
        }
    }

    /// Opens the highlighted main entry's submenu or grid and enters it, its
    /// first entry highlighted; false if it has none.
    fn enter(&mut self) -> bool {
        match MAIN[self.main].kind {
            Kind::Sub(_) if self.sub.is_none() => self.sub = Some(0),
            // The grid at its smallest size.
            Kind::Grid if self.grid.is_none() => self.grid = Some((1, 1)),
            _ => return false,
        }
        self.open = true;
        true
    }
}

/// Whether main entry `i` shows something beside it: a submenu or a grid.
fn opens(i: usize) -> bool {
    matches!(MAIN[i].kind, Kind::Sub(_) | Kind::Grid)
}

/// `Insert` for a block entry; anything else leaves the menu open.
fn chosen(entry: Option<&Entry>) -> Action {
    match entry.map(|entry| entry.kind) {
        Some(Kind::Block(block)) => Action::Insert(block),
        _ => Action::Stay,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_entry() -> impl Iterator<Item = &'static Entry> {
        MAIN.iter().flat_map(|entry| match &entry.kind {
            Kind::Sub(entries) => entries.iter().collect::<Vec<_>>(),
            Kind::Block(_) => vec![entry],
            Kind::Grid => Vec::new(),
        })
    }

    fn inserted(action: Action) -> &'static str {
        match action {
            Action::Insert(block) => block.text,
            other => panic!("{other:?}"),
        }
    }

    /// Every block's cursor lies in it on a char boundary; every label
    /// and description is one plain line; every callout names a type
    /// Crystal knows, and its block is that type's.
    #[test]
    fn the_catalogue_is_well_formed() {
        assert_eq!(every_entry().count(), 6 + 3 + 14 + 4);
        for entry in MAIN.iter().chain(every_entry()) {
            for text in [entry.label, entry.description] {
                assert!(!text.is_empty() && !text.chars().any(char::is_control));
            }
            if let Kind::Block(block) = entry.kind {
                assert!(block.text.is_char_boundary(block.cursor), "{}", entry.label);
                assert!(!block.text.contains('\r'));
            }
            match entry.sample {
                Sample::Callout(name) => {
                    assert!(crate::md::callout::TYPES.iter().any(|t| t.0 == name));
                    let Kind::Block(block) = entry.kind else {
                        panic!("{}", entry.label);
                    };
                    assert_eq!(block.text, format!("> [!{name}]\n> "));
                }
                Sample::Heading(level) => {
                    let Kind::Block(block) = entry.kind else {
                        panic!("{}", entry.label);
                    };
                    assert_eq!(block.text, format!("{} ", "#".repeat(level.into())));
                }
                Sample::Plain => {}
            }
        }
    }

    /// A table made from its size: a header, the `|---|` line and its
    /// rows, all empty cells; the cursor in the first; sized exactly.
    #[test]
    fn tables_are_made_from_their_size() {
        let (text, cursor) = table(3, 2);
        assert_eq!(
            text,
            "|  |  |  |\n| --- | --- | --- |\n|  |  |  |\n|  |  |  |"
        );
        assert_eq!(
            (cursor, text.len(), text.capacity()),
            (2, text.len(), text.len())
        );
        assert_eq!(table(1, 1).0, "|  |\n| --- |\n|  |");
        let (big, _) = table(GRID, GRID);
        assert_eq!(big.lines().count(), GRID + 2);
        assert_eq!(big.capacity(), big.len());
    }

    /// Keys: ↓ and j, ↑ and k wrap; → enters a submenu, ← leaves it;
    /// Enter inserts or enters; Esc closes; anything else passes.
    #[test]
    fn keys_move_enter_and_choose() {
        let mut menu = Menu::new((3, 4));
        assert_eq!(menu.key(&Key::Up), Action::Stay);
        assert_eq!(MAIN[menu.main].label, "Divider");
        assert_eq!(menu.key(&Key::Char('j')), Action::Stay);
        assert_eq!(menu.main, 0);
        // A block entry has no submenu: → does nothing.
        menu.key(&Key::Down);
        menu.key(&Key::Down);
        assert_eq!(MAIN[menu.main].label, "Table");
        // Table's grid: entered at 1 × 1, the arrows size it, within 1 to
        // `GRID`; ← at one column leaves it; Enter inserts that size.
        assert_eq!(menu.key(&Key::Right), Action::Stay);
        assert_eq!((menu.open, menu.grid), (true, Some((1, 1))));
        for key in [
            Key::Up,
            Key::Right,
            Key::Right,
            Key::Down,
            Key::Char('j'),
            Key::Char('k'),
        ] {
            assert_eq!(menu.key(&key), Action::Stay);
        }
        assert_eq!(menu.grid, Some((3, 2)));
        for _ in 0..10 {
            menu.key(&Key::Right);
            menu.key(&Key::Down);
        }
        assert_eq!(menu.grid, Some((GRID, GRID)));
        assert_eq!(menu.key(&Key::Char('x')), Action::Pass);
        for _ in 1..GRID {
            menu.key(&Key::Left);
        }
        assert_eq!(menu.key(&Key::Left), Action::Stay);
        assert_eq!((menu.open, menu.grid, menu.main), (false, None, 2));
        menu.key(&Key::Enter);
        menu.key(&Key::Down);
        assert_eq!(
            menu.key(&Key::Enter),
            Action::Table {
                columns: 1,
                rows: 2
            }
        );
        // Into Heading's submenu and down to H2.
        let mut menu = Menu::new((0, 0));
        menu.key(&Key::Right);
        assert_eq!((menu.open, menu.sub), (true, Some(0)));
        menu.key(&Key::Char('j'));
        assert_eq!(menu.described().label, "H2 heading");
        assert_eq!(inserted(menu.key(&Key::Enter)), "## ");
        // Wrapping in the submenu; ← back to the main menu.
        menu.key(&Key::Char('k'));
        menu.key(&Key::Char('k'));
        assert_eq!(menu.described().label, "H6 heading");
        menu.key(&Key::Left);
        assert_eq!((menu.open, menu.sub, menu.main), (false, None, 0));
        assert_eq!(menu.described().label, "Heading");
        // Enter on Callout enters it; down to Warning.
        menu.key(&Key::Down);
        menu.key(&Key::Down);
        menu.key(&Key::Down);
        assert_eq!(menu.key(&Key::Enter), Action::Stay);
        for _ in 0..7 {
            menu.key(&Key::Down);
        }
        assert_eq!(inserted(menu.key(&Key::Enter)), "> [!warning]\n> ");
        assert_eq!(menu.key(&Key::Esc), Action::Close);
        for key in [Key::Char('a'), Key::Tab, Key::Backspace, Key::Ctrl('s')] {
            assert_eq!(menu.key(&key), Action::Pass, "{key:?}");
        }
    }

    /// The mouse: moving over a main entry shows its submenu (or none),
    /// over a submenu entry highlights it; a click on a block inserts it,
    /// on Callout opens it; a click off the menu closes it, a right click
    /// off it passes; a hit past the entries shown is off the menu.
    #[test]
    fn the_mouse_hovers_and_chooses() {
        let mut menu = Menu::new((0, 0));
        menu.mouse(MouseEvent::Move, Some(Hit::Main(3)));
        assert_eq!((menu.main, menu.open, menu.sub), (3, true, None));
        assert_eq!(menu.submenu().map(<[Entry]>::len), Some(14));
        assert_eq!(menu.described().label, "Callout");
        menu.mouse(MouseEvent::Move, Some(Hit::Sub(7)));
        assert_eq!(menu.described().label, "Warning");
        // Past the submenu's end: nothing.
        menu.mouse(MouseEvent::Move, Some(Hit::Sub(14)));
        assert_eq!(menu.described().label, "Warning");
        assert_eq!(
            inserted(menu.mouse(MouseEvent::Press, Some(Hit::Sub(0)))),
            "> [!note]\n> "
        );
        // Over Quote: no submenu shown, and a submenu hit is off the menu.
        menu.mouse(MouseEvent::Move, Some(Hit::Main(4)));
        assert_eq!((menu.open, menu.submenu()), (false, None));
        assert_eq!(
            menu.mouse(MouseEvent::Press, Some(Hit::Sub(0))),
            Action::Close
        );
        assert_eq!(
            inserted(menu.mouse(MouseEvent::Press, Some(Hit::Main(4)))),
            "> "
        );
        // Over Table: its grid; over a cell, the size up to it; a click
        // there inserts that table. Off the grid, a grid hit is no hit.
        menu.mouse(MouseEvent::Move, Some(Hit::Main(2)));
        assert!(menu.grid_shown() && menu.grid.is_none());
        menu.mouse(MouseEvent::Move, Some(Hit::Grid(2, 1)));
        assert_eq!(menu.grid, Some((3, 2)));
        menu.mouse(MouseEvent::Move, Some(Hit::Grid(GRID, 0)));
        assert_eq!(menu.grid, Some((3, 2)), "past the grid");
        assert_eq!(
            menu.mouse(MouseEvent::Press, Some(Hit::Grid(3, 3))),
            Action::Table {
                columns: 4,
                rows: 4
            }
        );
        menu.mouse(MouseEvent::Move, Some(Hit::Main(4)));
        assert!(!menu.grid_shown() && menu.grid.is_none());
        assert_eq!(
            menu.mouse(MouseEvent::Press, Some(Hit::Grid(0, 0))),
            Action::Close
        );
        // A click on List opens it without choosing.
        assert_eq!(
            menu.mouse(MouseEvent::Press, Some(Hit::Main(1))),
            Action::Stay
        );
        assert_eq!(menu.submenu().map(<[Entry]>::len), Some(3));
        for event in [
            MouseEvent::Drag,
            MouseEvent::Release,
            MouseEvent::WheelUp,
            MouseEvent::WheelDown,
            MouseEvent::Move,
        ] {
            assert_eq!(menu.mouse(event, None), Action::Stay, "{event:?}");
        }
        assert_eq!(
            menu.mouse(MouseEvent::RightPress, Some(Hit::Main(0))),
            Action::Stay
        );
        assert_eq!(menu.mouse(MouseEvent::RightPress, None), Action::Pass);
        assert_eq!(menu.mouse(MouseEvent::Press, None), Action::Close);
        assert_eq!(
            menu.mouse(MouseEvent::Press, Some(Hit::Main(MAIN.len()))),
            Action::Close
        );
    }
}
