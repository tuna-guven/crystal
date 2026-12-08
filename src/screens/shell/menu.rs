//! A question with fixed answers, shown at the bottom of the shell in
//! place of the prompt (step QP1): `edit` of a missing note asks "Create
//! it?", `rm` asks "Delete it?".
//!
//! ```text
//! ────────────────────────────────────────
//!  plan does not exist. Create it?
//!
//!  ❯ 1. Yes
//!    2. No
//!
//!  ↑/↓ or 1-2 to choose · Enter to confirm · Esc to cancel
//! ```
//!
//! Terminal-free, like the pager: keys go in (`key`), rows come out
//! (`draw`). Only Enter confirms: a digit or an arrow moves the
//! selection, so one stray key never answers. A paste is no answer at all.
//! The question may hold a note's name, so it is kept sanitized and in
//! zeroizing memory (`SafeText`); the answers are Crystal's own words.

use crate::md::safe::{SafeText, sanitize};
use crate::screens::shell::keys::Key;
use crate::ui::grid::{Color, Grid, Mods, Style};
use crate::ui::layout::Rect;
use crate::ui::wrap::{Line, draw_line, wrap_each};

/// The most answers: one digit each.
const MAX_OPTIONS: usize = 9;
/// Text starts one column in, as under the rule.
const INDENT: u16 = 1;

const RULE_STYLE: Style = Style::PLAIN.mods(Mods::DIM);
const QUESTION_STYLE: Style = Style::PLAIN.mods(Mods::BOLD);
/// The selected answer, in the prompt's color.
const SELECTED_STYLE: Style = Style::PLAIN.fg(Color::Cyan).mods(Mods::BOLD);
const KEYS_STYLE: Style = Style::PLAIN.mods(Mods::DIM);

/// What a key did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// The panel stays open.
    Stay,
    /// Enter on answer number `i`, counted from 0.
    Chosen(usize),
    /// Esc or Ctrl+C.
    Cancelled,
}

pub struct Menu {
    question: SafeText,
    options: &'static [&'static str],
    selected: usize,
}

/// One row of the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Rule,
    /// Line `i` of the wrapped question.
    Question(usize),
    Blank,
    /// Answer `i`.
    Option(usize),
    Keys,
}

impl Menu {
    /// Asks `question` (sanitized here), with `options` (at most 9; more
    /// are not shown) and `selected` chosen first.
    pub fn new(question: &str, options: &'static [&'static str], selected: usize) -> Self {
        let options = &options[..options.len().min(MAX_OPTIONS)];
        Self {
            question: sanitize(question),
            options,
            selected: selected.min(options.len().saturating_sub(1)),
        }
    }

    /// The question, sanitized: the shell echoes it with the answer.
    pub fn question(&self) -> &str {
        self.question.as_str()
    }

    /// The label of answer `i`.
    pub fn option(&self, i: usize) -> &'static str {
        self.options.get(i).copied().unwrap_or("")
    }

    /// ↑/↓, k/j or Shift+Tab/Tab move the selection, without wrapping
    /// around; a digit selects that answer; Enter confirms; Esc and
    /// Ctrl+C cancel. Every other key, a paste too, does nothing.
    pub fn key(&mut self, key: &Key) -> Choice {
        let last = self.options.len().saturating_sub(1);
        match key {
            Key::Up | Key::Char('k') | Key::BackTab => {
                self.selected = self.selected.saturating_sub(1)
            }
            Key::Down | Key::Char('j') | Key::Tab => self.selected = (self.selected + 1).min(last),
            Key::Char(c) => {
                if let Some(d) = c.to_digit(10)
                    && let Ok(d) = usize::try_from(d)
                    && (1..=self.options.len()).contains(&d)
                {
                    self.selected = d - 1;
                }
            }
            Key::Enter if self.options.is_empty() => return Choice::Cancelled,
            Key::Enter => return Choice::Chosen(self.selected),
            Key::Esc | Key::Ctrl('c') => return Choice::Cancelled,
            _ => {}
        }
        Choice::Stay
    }

    /// The question wrapped to `width` columns, less the indent.
    fn lines(&self, width: u16) -> Vec<Line> {
        let spans = self.question.spans(QUESTION_STYLE);
        let mut lines = Vec::new();
        wrap_each(&spans, width.saturating_sub(INDENT), |line| {
            lines.push(line.to_vec());
        });
        lines
    }

    /// The rows drawn in an area `width` wide and at most `height` high:
    /// all of them when they fit; else without the rule and blank rows,
    /// then without the key line, then with the question cut. The answers
    /// stay as long as there are rows for them.
    fn layout(&self, questions: usize, height: u16) -> Vec<Row> {
        let height = usize::from(height);
        let answers = (0..self.options.len()).map(Row::Option);
        let mut rows: Vec<Row> = [Row::Rule]
            .into_iter()
            .chain((0..questions).map(Row::Question))
            .chain([Row::Blank])
            .chain(answers.clone())
            .chain([Row::Blank, Row::Keys])
            .collect();
        if rows.len() > height {
            rows.retain(|r| !matches!(r, Row::Rule | Row::Blank));
        }
        if rows.len() > height {
            rows.retain(|r| *r != Row::Keys);
        }
        if rows.len() > height {
            let kept = height.saturating_sub(self.options.len());
            rows = (0..questions.min(kept))
                .map(Row::Question)
                .chain(answers)
                .take(height)
                .collect();
        }
        rows
    }

    /// How many rows the panel takes in an area `width` wide with
    /// `height` rows free.
    pub fn height(&self, width: u16, height: u16) -> u16 {
        let rows = self.layout(self.lines(width).len(), height).len();
        u16::try_from(rows).unwrap_or(height)
    }

    /// Draws the panel from the top of `area`.
    pub fn draw(&self, grid: &mut Grid, area: Rect) {
        if area.is_empty() {
            return;
        }
        let lines = self.lines(area.width);
        let spans = self.question.spans(QUESTION_STYLE);
        let x = area.x + INDENT;
        let room = area.width.saturating_sub(INDENT);
        for (y, row) in (area.y..area.bottom()).zip(self.layout(lines.len(), area.height)) {
            match row {
                Row::Rule => {
                    for column in area.x..area.right() {
                        grid.put_str(column, y, "─", RULE_STYLE, 1);
                    }
                }
                Row::Question(i) => {
                    if let Some(line) = lines.get(i) {
                        draw_line(grid, x, y, room, line, &spans);
                    }
                }
                Row::Blank => {}
                Row::Option(i) => {
                    let (marker, style) = if i == self.selected {
                        ("❯ ", SELECTED_STYLE)
                    } else {
                        ("  ", Style::PLAIN)
                    };
                    let number = [b'1' + u8::try_from(i).unwrap_or(0), b'.', b' '];
                    let number = std::str::from_utf8(&number).unwrap_or("");
                    let mut used = grid.put_str(x, y, marker, SELECTED_STYLE, room);
                    for part in [number, self.option(i)] {
                        used += grid.put_str(x + used, y, part, style, room - used);
                    }
                }
                Row::Keys => {
                    let keys = format!(
                        "↑/↓ or 1-{} to choose · Enter to confirm · Esc to cancel",
                        self.options.len()
                    );
                    grid.put_str(x, y, &keys, KEYS_STYLE, room);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const YES_NO: &[&str] = &["Yes", "No"];

    fn rows(menu: &Menu, width: u16, height: u16) -> Vec<String> {
        let mut grid = Grid::new(width, height);
        let used = menu.height(width, height);
        menu.draw(&mut grid, Rect::new(0, 0, width, used));
        (0..used)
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
    fn keys_move_and_only_enter_confirms() {
        let mut m = Menu::new("Create it?", YES_NO, 0);
        assert_eq!(m.key(&Key::Up), Choice::Stay, "no wrapping");
        assert_eq!(m.selected, 0);
        for down in [Key::Down, Key::Char('j'), Key::Tab] {
            m.selected = 0;
            assert_eq!(m.key(&down), Choice::Stay);
            assert_eq!(m.selected, 1);
            assert_eq!(m.key(&down), Choice::Stay);
            assert_eq!(m.selected, 1, "no wrapping");
        }
        for up in [Key::Up, Key::Char('k'), Key::BackTab] {
            m.selected = 1;
            m.key(&up);
            assert_eq!(m.selected, 0);
        }
        // A digit selects, never confirms; one past the answers does nothing.
        assert_eq!(m.key(&Key::Char('2')), Choice::Stay);
        assert_eq!(m.selected, 1);
        for nothing in [
            Key::Char('3'),
            Key::Char('0'),
            Key::Char('y'),
            Key::Char('٢'),
        ] {
            assert_eq!(m.key(&nothing), Choice::Stay);
            assert_eq!(m.selected, 1);
        }
        assert_eq!(m.key(&Key::Enter), Choice::Chosen(1));
        m.key(&Key::Char('1'));
        assert_eq!(m.key(&Key::Enter), Choice::Chosen(0));
        assert_eq!(m.key(&Key::Esc), Choice::Cancelled);
        assert_eq!(m.key(&Key::Ctrl('c')), Choice::Cancelled);
    }

    /// A paste neither moves nor answers: pasted text is never keys.
    #[test]
    fn a_paste_is_no_answer() {
        let mut m = Menu::new("Delete it?", YES_NO, 1);
        let paste = Key::Paste {
            text: zeroize::Zeroizing::new("1\r".to_owned()),
            cut: false,
            cleaned: false,
        };
        assert_eq!(m.key(&paste), Choice::Stay);
        assert_eq!(m.selected, 1);
    }

    #[test]
    fn selected_first_is_kept_in_range() {
        assert_eq!(Menu::new("q", YES_NO, 1).selected, 1);
        assert_eq!(Menu::new("q", YES_NO, 7).selected, 1);
        let mut none = Menu::new("q", &[], 0);
        assert_eq!(none.key(&Key::Enter), Choice::Cancelled);
        assert_eq!(none.key(&Key::Down), Choice::Stay);
    }

    #[test]
    fn draws_the_panel() {
        let m = Menu::new("plan does not exist. Create it?", YES_NO, 0);
        assert_eq!(
            rows(&m, 60, 20),
            [
                "─".repeat(60).as_str(),
                " plan does not exist. Create it?",
                "",
                " ❯ 1. Yes",
                "   2. No",
                "",
                " ↑/↓ or 1-2 to choose · Enter to confirm · Esc to cancel",
            ]
        );
        let m = Menu::new("Delete plan?", YES_NO, 1);
        let shown = rows(&m, 60, 20);
        assert_eq!(shown[3..5], ["   1. Yes", " ❯ 2. No"]);
    }

    /// A long question wraps; a short screen drops the spacing, then the
    /// key line, then the question, and keeps the answers.
    #[test]
    fn fits_small_screens() {
        let m = Menu::new("work/a long name does not exist. Create it?", YES_NO, 0);
        let shown = rows(&m, 20, 20);
        assert_eq!(shown.len(), 1 + 3 + 1 + 2 + 2, "{shown:?}");
        assert_eq!(
            shown[1..4],
            [" work/a long name", " does not exist.", " Create it?"]
        );
        assert_eq!(
            rows(&m, 20, 6),
            [
                " work/a long name",
                " does not exist.",
                " Create it?",
                " ❯ 1. Yes",
                "   2. No",
                " ↑/↓ or 1-2 to choos"
            ]
        );
        assert_eq!(
            rows(&m, 20, 5),
            [
                " work/a long name",
                " does not exist.",
                " Create it?",
                " ❯ 1. Yes",
                "   2. No"
            ]
        );
        assert_eq!(
            rows(&m, 20, 3),
            [" work/a long name", " ❯ 1. Yes", "   2. No"]
        );
        assert_eq!(rows(&m, 20, 1), [" ❯ 1. Yes"]);
        assert!(rows(&m, 20, 0).is_empty());
        assert!(rows(&m, 0, 5).iter().all(String::is_empty));
    }

    /// A name with a control character shows it spelled out, never raw.
    #[test]
    fn the_question_is_sanitized() {
        let m = Menu::new("a\u{1b}[2Jb does not exist. Create it?", YES_NO, 0);
        assert!(!m.question().contains('\u{1b}'));
        let shown = rows(&m, 60, 20);
        assert!(shown[1].starts_with(" a<U+001B>[2Jb"), "{shown:?}");
    }
}
