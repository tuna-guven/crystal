//! The Crystal shell (decision 0033): a prompt on the bottom
//! row, command output scrolling above it, all on the alternate screen and
//! in memory only. The scrollback, the history and the line being typed
//! are zeroizing and are dropped (wiped) on lock and exit.
//!
//! This module is terminal-free: keys go in (`key`), a frame comes out
//! (`draw`), so it is tested without a pty. Commands that need the vault
//! are returned to the caller as `Action::Command`.

pub mod complete;
pub mod keys;
pub mod line;
pub mod menu;
pub mod parse;
pub mod scrollback;

use std::collections::VecDeque;

use zeroize::Zeroizing;

use crate::ui::grid::{Color, Grid, Mods, Style};
use crate::vault::VaultName;
use complete::{Context, Names};
use keys::Key;
use line::Line;
use menu::{Choice, Menu};
use scrollback::Scrollback;

/// The most commands remembered.
pub const MAX_HISTORY: usize = 200;

const PROMPT_STYLE: Style = Style::PLAIN.fg(Color::Cyan).mods(Mods::BOLD);
const ECHO_STYLE: Style = Style::PLAIN.mods(Mods::DIM);
pub const ERROR_STYLE: Style = Style::PLAIN.fg(Color::Red);

/// A paste longer than the prompt line (or than any paste may be) was cut
/// (decision 0045).
pub const PASTE_CUT: &str = "The paste was cut: it was longer than the line holds.";

pub const HELP: &str = "\
Commands:
  ls [FOLDER]   notes and folders as a tree
  search        the search screen: type, Tab switches Text, Tags and Linked,
                Enter opens a note (or picks a tag or name), Esc returns here
  search TEXT   notes whose name or text holds TEXT, ignoring case (--text)
  search --tags [TAG]   every tag; or the notes with TAG or a tag below it
  search --linked NAME  the notes NAME links to, and those linking to it
  edit NAME     the note in the editor, styled where you are not typing:
                Ctrl+S saves, Ctrl+E shows it rendered (to read it; links
                followed with n/N and Enter), Ctrl+Q closes. A missing NAME
                (FOLDER/NAME in a folder) is created as a Markdown note
                after you choose Yes, once Ctrl+S saves it
  mv OLD NEW    rename or move a note; [[links]] to it follow
  rm NAME       delete a note for good, after you choose Yes
  links         every [[link]] that leads nowhere
  set           the settings; set readable_line_length N (105 to 305, or off)
  help, clear   this list; clear the screen (Ctrl+L)
  lock          wipe the notes from memory and ask for the passphrase again
  quit          lock the vault and leave (also exit, or Ctrl+D on an empty line)
Names with spaces go in quotes: search \"two words\".
Keys: Tab completes commands and names; arrows, Home and End move; Ctrl+U, Ctrl+K and Ctrl+W delete; Up and Down
recall commands; PgUp and PgDn scroll; Ctrl+C clears the line.";

/// What the caller should do after a key.
pub enum Action {
    Nothing,
    /// Enter on answer number `i` (from 0) of the question `ask` showed.
    Chosen(usize),
    /// Esc or Ctrl+C on the question `ask` showed.
    Cancelled,
    Quit,
    /// `lock`: the caller wipes the session and asks for the passphrase
    /// (decision 0048).
    Lock,
    /// A command for the caller: its words (the first is the command).
    Command(Vec<Zeroizing<String>>),
}

pub struct Shell {
    /// `crystal:NAME> `: the vault name is validated ASCII, not note text.
    prompt: String,
    line: Line,
    output: Scrollback,
    history: VecDeque<Zeroizing<String>>,
    /// While walking the history: the entry shown, and the line that was
    /// being typed before.
    recalled: Option<(usize, Zeroizing<String>)>,
    /// Lines scrolled up from the bottom.
    scroll: usize,
    /// Rows of output last drawn, for PgUp and PgDn.
    page: usize,
    /// Note names and tags, for completion.
    names: Names,
    /// The last key was a Tab that could not complete further: the next
    /// one lists the options.
    tabbed: bool,
    /// A question shown in place of the prompt (`ask`), until answered.
    menu: Option<Menu>,
}

impl Shell {
    pub fn new(vault: &VaultName) -> Self {
        Self {
            prompt: format!("crystal:{}> ", vault.as_str()),
            line: Line::new(),
            output: Scrollback::new(),
            history: VecDeque::new(),
            recalled: None,
            scroll: 0,
            page: 1,
            names: Names::default(),
            tabbed: false,
            menu: None,
        }
    }

    /// Shows `question` in place of the prompt, with `options` and
    /// `selected` chosen first (`menu`). Keys go to it until Enter, Esc or
    /// Ctrl+C, which `key` returns as `Chosen` or `Cancelled`; the line
    /// being typed is kept.
    pub fn ask(&mut self, question: &str, options: &'static [&'static str], selected: usize) {
        self.menu = Some(Menu::new(question, options, selected));
        self.scroll = 0;
    }

    /// A key while a question is open: PgUp and PgDn still scroll the
    /// output; every other key goes to the question. The answer is echoed
    /// dimmed after the question, as a typed command is.
    fn answer(&mut self, key: &Key) -> Action {
        match key {
            Key::PageUp => self.scroll = self.scroll.saturating_add(self.page.max(1)),
            Key::PageDown => self.scroll = self.scroll.saturating_sub(self.page.max(1)),
            _ => {}
        }
        let Some(menu) = &mut self.menu else {
            return Action::Nothing;
        };
        let (choice, said) = match menu.key(key) {
            Choice::Stay => return Action::Nothing,
            Choice::Chosen(i) => (Action::Chosen(i), menu.option(i)),
            Choice::Cancelled => (Action::Cancelled, "Esc"),
        };
        let question = menu.question();
        let mut echo = Zeroizing::new(String::with_capacity(question.len() + 1 + said.len()));
        echo.push_str(question);
        echo.push(' ');
        echo.push_str(said);
        self.menu = None;
        self.print(&echo, ECHO_STYLE);
        choice
    }

    /// The note names and tags Tab completes after a command.
    pub fn set_names(&mut self, names: Names) {
        self.names = names;
    }

    /// Tab: complete the word before the cursor (`complete`).
    fn complete(&mut self) {
        let word = complete::word_at(self.line.as_str(), self.line.cursor());
        let before = &self.line.as_str()[..word.start];
        let options: Vec<&str> = match complete::context(&word, before) {
            Context::Commands => complete::options(&word.text, complete::COMMANDS.iter().copied()),
            Context::Flags => complete::options(&word.text, complete::FLAGS.iter().copied()),
            // With the `#` when it was typed, else without.
            Context::Tags => {
                let hash = usize::from(!word.text.starts_with('#'));
                let tags = self.names.tags.iter().map(|t| t.get(hash..).unwrap_or(""));
                complete::options(&word.text, tags)
            }
            Context::Names => {
                complete::options(&word.text, self.names.notes.iter().map(|n| n.as_str()))
            }
        };
        let replacement = match options.as_slice() {
            [] => return,
            [one] => {
                let mut done = complete::quoted(one, true);
                if !one.ends_with('/') {
                    done.push(' ');
                }
                done
            }
            several => {
                let shared = complete::shared_prefix(several);
                if shared.chars().count() > word.text.chars().count() {
                    complete::quoted(shared, false)
                } else {
                    if self.tabbed {
                        let shown = several.iter().take(50);
                        let mut list = Zeroizing::new(String::with_capacity(
                            shown.clone().map(|o| o.len() + 3).sum(),
                        ));
                        for option in shown {
                            list.push_str(option);
                            list.push_str("   ");
                        }
                        self.print(&list, ECHO_STYLE);
                    }
                    self.tabbed = true;
                    return;
                }
            }
        };
        self.line.replace_before_cursor(word.start, &replacement);
    }

    /// How many output entries there are (tests).
    #[cfg(test)]
    pub fn output_len(&self) -> usize {
        self.output.len()
    }

    /// Adds output (sanitized by the scrollback).
    pub fn print(&mut self, text: &str, style: Style) {
        self.output.push(text, style);
        self.scroll = 0;
    }

    /// `print`, with `label` (a note's type, decision 0038) dimmed after
    /// the text.
    pub fn print_labeled(&mut self, text: &str, style: Style, label: &'static str) {
        self.output.push_labeled(text, style, label);
        self.scroll = 0;
    }

    pub fn key(&mut self, key: Key) -> Action {
        // The shell never turns mouse reports on; one still on its way
        // after the editor closed changes nothing (decision 0073).
        if matches!(key, Key::Mouse { .. } | Key::Theme { .. }) {
            return Action::Nothing;
        }
        let key = key.without_shift();
        if self.menu.is_some() {
            return self.answer(&key);
        }
        if key != Key::Tab {
            self.tabbed = false;
        }
        if !matches!(key, Key::PageUp | Key::PageDown) {
            self.scroll = 0;
        }
        match key {
            Key::Char(c) => {
                let mut buf = [0u8; 4];
                self.line.insert(c.encode_utf8(&mut buf));
            }
            Key::Paste { text, cut, cleaned } => {
                let fits = self.line.insert(&keys::one_line(&text));
                if cut || !fits {
                    self.print(PASTE_CUT, ERROR_STYLE);
                // As in the editor (decision 0047):
                // only when text went in and differs from what was copied.
                } else if cleaned && !text.is_empty() {
                    self.print(crate::editor::PASTE_CLEANED, Style::PLAIN);
                }
            }
            Key::Enter => return self.submit(),
            Key::Backspace => self.line.backspace(),
            Key::Delete => self.line.delete(),
            Key::Left => self.line.left(),
            Key::Right => self.line.right(),
            Key::Home | Key::Ctrl('a') => self.line.home(),
            Key::End | Key::Ctrl('e') => self.line.end(),
            Key::Ctrl('u') => self.line.kill_before(),
            Key::Ctrl('k') => self.line.kill_after(),
            Key::Ctrl('w') => self.line.kill_word(),
            Key::Ctrl('c') => {
                self.line.clear();
                self.recalled = None;
            }
            Key::Ctrl('d') if self.line.is_empty() => return Action::Quit,
            Key::Ctrl('d') => self.line.delete(),
            Key::Ctrl('l') => self.output.clear(),
            Key::Up => self.recall_older(),
            Key::Down => self.recall_newer(),
            Key::PageUp => self.scroll = self.scroll.saturating_add(self.page.max(1)),
            Key::PageDown => self.scroll = self.scroll.saturating_sub(self.page.max(1)),
            // Completion comes with the commands (L7); other keys do nothing.
            Key::Tab => self.complete(),
            Key::BackTab | Key::Esc | Key::Ctrl(_) => {}
            // Returned early above.
            Key::Mouse { .. } | Key::Theme { .. } => {}
            // Turned into plain keys by `without_shift` above.
            Key::ShiftLeft
            | Key::ShiftRight
            | Key::ShiftUp
            | Key::ShiftDown
            | Key::ShiftHome
            | Key::ShiftEnd => {}
        }
        Action::Nothing
    }

    fn recall_older(&mut self) {
        let next = match &self.recalled {
            None if self.history.is_empty() => return,
            None => self.history.len() - 1,
            Some((0, _)) => return,
            Some((i, _)) => i - 1,
        };
        if self.recalled.is_none() {
            self.recalled = Some((next, self.line.take()));
        } else if let Some((i, _)) = &mut self.recalled {
            *i = next;
        }
        self.line.set(&self.history[next]);
    }

    fn recall_newer(&mut self) {
        match self.recalled.take() {
            None => {}
            Some((i, draft)) if i + 1 >= self.history.len() => self.line.set(&draft),
            Some((i, draft)) => {
                self.line.set(&self.history[i + 1]);
                self.recalled = Some((i + 1, draft));
            }
        }
    }

    /// Enter: echo the line, remember it, and run it.
    fn submit(&mut self) -> Action {
        self.recalled = None;
        let typed = self.line.take();
        let mut echo = Zeroizing::new(String::with_capacity(self.prompt.len() + typed.len()));
        echo.push_str(&self.prompt);
        echo.push_str(&typed);
        self.print(&echo, ECHO_STYLE);
        if typed.trim().is_empty() {
            return Action::Nothing;
        }
        if self.history.back().map(|h| h.as_str()) != Some(typed.as_str()) {
            if self.history.len() == MAX_HISTORY {
                self.history.pop_front();
            }
            self.history
                .push_back(Zeroizing::new(typed.as_str().to_owned()));
        }
        let words = match parse::words(&typed) {
            Ok(words) => words,
            Err(e) => {
                self.print(&e.to_string(), ERROR_STYLE);
                return Action::Nothing;
            }
        };
        match words.first().map(|w| w.as_str()) {
            None => Action::Nothing,
            Some("help") => {
                self.print(HELP, Style::PLAIN);
                Action::Nothing
            }
            Some("clear") => {
                self.output.clear();
                Action::Nothing
            }
            Some("quit" | "exit") => Action::Quit,
            Some("lock") => Action::Lock,
            Some(_) => Action::Command(words),
        }
    }

    /// The output from the top row and the prompt right below it; a
    /// question `ask` showed takes the bottom rows of the screen instead,
    /// as in Claude Code.
    pub fn draw(&mut self, grid: &mut Grid) {
        let area = grid.area();
        let rows = match &self.menu {
            Some(menu) => menu.height(area.width, area.height),
            None => 1,
        };
        let (output, prompt_row) = area.split_bottom(rows);
        self.page = usize::from(output.height).saturating_sub(1).max(1);
        let (scroll, drawn) = self.output.draw(grid, output, self.scroll);
        self.scroll = scroll;
        if prompt_row.is_empty() {
            return;
        }
        if let Some(menu) = &self.menu {
            // The last `rows` rows, whatever the output above fills.
            menu.draw(grid, prompt_row);
            return;
        }
        // Right below the output, as in a terminal: the top row in a
        // fresh or cleared shell, the bottom row once the output fills the
        // screen (decision 0049).
        let y = output.y + drawn;
        let width = prompt_row.width;
        let used = grid.put_str(0, y, &self.prompt, PROMPT_STYLE, width);
        self.line.draw(grid, used, y, width - used);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    fn shell() -> Shell {
        Shell::new(&VaultName::new(OsString::from("diary")).unwrap())
    }

    fn type_text(shell: &mut Shell, text: &str) -> Action {
        let mut last = Action::Nothing;
        for c in text.chars() {
            last = shell.key(if c == '\r' { Key::Enter } else { Key::Char(c) });
        }
        last
    }

    fn screen(shell: &mut Shell, width: u16, height: u16) -> Vec<String> {
        let mut grid = Grid::new(width, height);
        shell.draw(&mut grid);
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
    fn prompt_and_echo() {
        let mut s = shell();
        // A fresh shell starts at the top (decision 0049).
        assert_eq!(screen(&mut s, 30, 2), ["crystal:diary>", ""]);
        type_text(&mut s, "help");
        assert_eq!(screen(&mut s, 30, 2)[0], "crystal:diary> help");
        assert!(matches!(s.key(Key::Enter), Action::Nothing));
        let rows = screen(&mut s, 80, 60);
        assert_eq!(rows[0], "crystal:diary> help", "the echo, on top");
        assert!(rows.iter().any(|r| r.starts_with("Commands:")), "{rows:?}");
        // The prompt follows the output: right below it, with only empty
        // rows after it.
        let prompt = rows.iter().rposition(|r| !r.is_empty()).unwrap();
        assert_eq!(rows[prompt], "crystal:diary>");
        assert!(
            prompt < rows.len() - 1,
            "not pushed to the bottom: {rows:?}"
        );
    }

    /// A blank line, `help`, `clear` and a line that does not parse are
    /// `Nothing`.
    #[test]
    fn a_blank_line_is_nothing() {
        let mut s = shell();
        assert!(matches!(s.key(Key::Enter), Action::Nothing));
        assert!(matches!(type_text(&mut s, "   \r"), Action::Nothing));
        assert!(matches!(type_text(&mut s, "clear\r"), Action::Nothing));
        assert!(matches!(type_text(&mut s, "\"open\r"), Action::Nothing));
    }

    /// A question takes the bottom rows of the screen, the output staying
    /// at the top; keys go to it, the answer is echoed, and the prompt
    /// comes back right below the output.
    #[test]
    fn a_question_replaces_the_prompt() {
        let mut s = shell();
        type_text(&mut s, "edit plan\r");
        s.ask("plan does not exist. Create it?", &["Yes", "No"], 0);
        let rows = screen(&mut s, 60, 12);
        assert_eq!(rows[0], "crystal:diary> edit plan");
        assert!(rows[1..5].iter().all(String::is_empty), "{rows:?}");
        assert!(rows[5].starts_with('─'), "{rows:?}");
        assert_eq!(rows[6], " plan does not exist. Create it?");
        assert_eq!(rows[8..10], [" ❯ 1. Yes", "   2. No"]);
        assert!(rows[11].starts_with(" ↑/↓"), "the bottom row: {rows:?}");
        assert!(!rows.iter().any(|r| r == "crystal:diary>"), "no prompt");
        // Typing goes to the question, not the line; PgUp still scrolls.
        assert!(matches!(type_text(&mut s, "ls"), Action::Nothing));
        assert!(matches!(s.key(Key::PageUp), Action::Nothing));
        assert!(matches!(s.key(Key::Down), Action::Nothing));
        assert!(matches!(s.key(Key::Enter), Action::Chosen(1)));
        assert!(s.line.is_empty());
        let rows = screen(&mut s, 60, 12);
        assert_eq!(
            rows[..3],
            [
                "crystal:diary> edit plan",
                "plan does not exist. Create it? No",
                "crystal:diary>",
            ]
        );
        // Esc cancels, and the line typed before is kept.
        type_text(&mut s, "half");
        s.ask("Delete plan?", &["Yes", "No"], 1);
        assert!(matches!(s.key(Key::Ctrl('d')), Action::Nothing), "no quit");
        assert!(matches!(s.key(Key::Esc), Action::Cancelled));
        assert_eq!(s.line.as_str(), "half");
        assert_eq!(
            screen(&mut s, 60, 12)[2..4],
            ["Delete plan? Esc", "crystal:diary> half"]
        );
    }

    /// A paste while a question is open is dropped: it neither answers
    /// nor reaches the line.
    #[test]
    fn a_paste_never_answers() {
        let mut s = shell();
        s.ask("Delete plan?", &["Yes", "No"], 1);
        let mut decoder = keys::Decoder::new();
        let mut keys = Vec::new();
        decoder.feed(b"\x1b[200~1\r\x1b[201~", true, &mut keys);
        for key in keys.drain(..) {
            assert!(matches!(s.key(key), Action::Nothing));
        }
        assert!(s.line.is_empty());
        assert!(
            matches!(s.key(Key::Enter), Action::Chosen(1)),
            "No still selected"
        );
    }

    #[test]
    fn commands_go_to_the_caller() {
        let mut s = shell();
        match type_text(&mut s, "view \"work/a b\"\r") {
            Action::Command(words) => {
                let words: Vec<&str> = words.iter().map(|w| w.as_str()).collect();
                assert_eq!(words, ["view", "work/a b"]);
            }
            _ => panic!("not a command"),
        }
        assert!(matches!(type_text(&mut s, "quit\r"), Action::Quit));
        assert!(matches!(type_text(&mut s, "lock\r"), Action::Lock));
        assert!(matches!(type_text(&mut s, "exit\r"), Action::Quit));
        assert!(matches!(s.key(Key::Ctrl('d')), Action::Quit));
        assert!(matches!(type_text(&mut s, "x"), Action::Nothing));
        assert!(
            matches!(s.key(Key::Ctrl('d')), Action::Nothing),
            "not on a typed line"
        );
    }

    #[test]
    fn parse_errors_and_clear() {
        let mut s = shell();
        type_text(&mut s, "edit \"open\r");
        assert!(
            screen(&mut s, 40, 3)
                .iter()
                .any(|r| r == "a quote is not closed")
        );
        type_text(&mut s, "clear\r");
        assert_eq!(screen(&mut s, 40, 3), ["crystal:diary>", "", ""]);
    }

    #[test]
    fn history_recall() {
        let mut s = shell();
        type_text(&mut s, "first\r");
        type_text(&mut s, "second\r");
        type_text(&mut s, "second\r");
        type_text(&mut s, "draft");
        s.key(Key::Up);
        assert_eq!(s.line.as_str(), "second", "repeats are kept once");
        s.key(Key::Up);
        assert_eq!(s.line.as_str(), "first");
        s.key(Key::Up);
        assert_eq!(s.line.as_str(), "first");
        s.key(Key::Down);
        assert_eq!(s.line.as_str(), "second");
        s.key(Key::Down);
        assert_eq!(s.line.as_str(), "draft", "the draft comes back");
        for i in 0..MAX_HISTORY + 10 {
            type_text(&mut s, &format!("c{i}\r"));
        }
        assert_eq!(s.history.len(), MAX_HISTORY);
    }

    #[test]
    fn paging_and_editing_keys() {
        let mut s = shell();
        for i in 0..20 {
            s.print(&format!("line {i}"), Style::PLAIN);
        }
        assert_eq!(screen(&mut s, 20, 4)[2], "line 19");
        s.key(Key::PageUp);
        assert_eq!(screen(&mut s, 20, 4)[2], "line 17");
        s.key(Key::PageDown);
        assert_eq!(screen(&mut s, 20, 4)[2], "line 19");
        type_text(&mut s, "abc");
        s.key(Key::Left);
        s.key(Key::Ctrl('k'));
        assert_eq!(s.line.as_str(), "ab");
        s.key(Key::Ctrl('c'));
        assert!(s.line.is_empty());
        // A full screen keeps the prompt on the bottom row; Ctrl+L clears
        // the output and the prompt returns to the top.
        assert_eq!(screen(&mut s, 20, 4)[3], "crystal:diary>");
        s.key(Key::Ctrl('l'));
        assert_eq!(screen(&mut s, 20, 2), ["crystal:diary>", ""]);
    }

    // A long line scrolls sideways so the cursor stays on screen.
    #[test]
    fn long_lines_keep_the_cursor_visible() {
        let mut s = shell();
        type_text(&mut s, &"x".repeat(100));
        type_text(&mut s, "END");
        let row = &screen(&mut s, 30, 1)[0];
        assert!(
            row.starts_with("crystal:diary> ") && row.ends_with("END"),
            "{row}"
        );
        assert!(row.chars().count() <= 30);
    }

    #[test]
    fn tab_completes_commands_names_and_folders() {
        let mut s = shell();
        let owned = |list: &[&str]| -> Vec<Zeroizing<String>> {
            list.iter()
                .map(|n| Zeroizing::new((*n).to_owned()))
                .collect()
        };
        s.set_names(Names {
            notes: owned(&[
                "work/projects/Roadmap",
                "work/meeting 2026-11-07",
                "welcome",
            ]),
            tags: owned(&["#Work", "#idea/sub"]),
        });
        type_text(&mut s, "ed");
        s.key(Key::Tab);
        assert_eq!(s.line.as_str(), "edit ");
        type_text(&mut s, "wo");
        s.key(Key::Tab);
        assert_eq!(s.line.as_str(), "edit work/", "a folder, no space");
        type_text(&mut s, "m");
        s.key(Key::Tab);
        assert_eq!(
            s.line.as_str(),
            "edit \"work/meeting 2026-11-07\" ",
            "quoted"
        );
        assert!(matches!(s.key(Key::Enter), Action::Command(_)));
        // `search`'s flags, then tags, with or without `#` (decision 0087).
        type_text(&mut s, "search --ta");
        s.key(Key::Tab);
        assert_eq!(s.line.as_str(), "search --tags ");
        type_text(&mut s, "w");
        s.key(Key::Tab);
        assert_eq!(s.line.as_str(), "search --tags Work ");
        s.key(Key::Ctrl('u'));
        type_text(&mut s, "search --tags #i");
        s.key(Key::Tab);
        assert_eq!(s.line.as_str(), "search --tags #idea/");
        s.key(Key::Ctrl('u'));
        type_text(&mut s, "search --linked wel");
        s.key(Key::Tab);
        assert_eq!(s.line.as_str(), "search --linked welcome ");
        s.key(Key::Ctrl('u'));
        // Several options: the shared part, then a list on the second Tab.
        type_text(&mut s, "edit w");
        s.key(Key::Tab);
        assert_eq!(s.line.as_str(), "edit w");
        s.key(Key::Tab);
        let rows = screen(&mut s, 80, 4);
        assert!(
            rows.iter()
                .any(|r| r.contains("welcome") && r.contains("work/")),
            "{rows:?}"
        );
        // Nothing matches: nothing changes.
        s.key(Key::Ctrl('u'));
        type_text(&mut s, "zz");
        s.key(Key::Tab);
        assert_eq!(s.line.as_str(), "zz");
    }

    #[test]
    fn hostile_paste_is_inert() {
        let mut s = shell();
        let before = s.output_len();
        let mut decoder = keys::Decoder::new();
        let mut keys = Vec::new();
        decoder.feed(b"\x1b[200~quit\r\nview \x1b[2J\x1b[201~", true, &mut keys);
        for key in keys.drain(..) {
            assert!(matches!(s.key(key), Action::Nothing), "a paste never runs");
        }
        assert_eq!(s.line.as_str(), "quit view [2J");
        // The ESC was dropped, so the shell says the paste was sanitized
        // (decision 0047), once.
        assert_eq!(s.output_len(), before + 1);
        let shown = screen(&mut s, 60, 10);
        assert!(
            shown.iter().any(|l| l == crate::editor::PASTE_CLEANED),
            "{shown:?}"
        );
        // A clean paste says nothing.
        s.key(Key::Ctrl('u'));
        decoder.feed(b"\x1b[200~ls\r\x1b[201~", true, &mut keys);
        for key in keys.drain(..) {
            s.key(key);
        }
        assert_eq!(s.output_len(), before + 1);
    }

    /// A paste that does not fit the line is cut, and the shell says so;
    /// one that fits says nothing.
    #[test]
    fn a_cut_paste_is_reported() {
        let mut s = shell();
        let before = s.output_len();
        let paste = |text: String, cut| Key::Paste {
            text: Zeroizing::new(text),
            cut,
            cleaned: false,
        };
        s.key(paste("short".into(), false));
        assert_eq!(s.output_len(), before);
        s.key(paste("x".repeat(line::MAX_LINE), false));
        assert_eq!(s.line.as_str().len(), line::MAX_LINE);
        assert_eq!(s.output_len(), before + 1);
        s.key(Key::Ctrl('u'));
        s.key(paste("y".into(), true));
        assert_eq!(s.output_len(), before + 2, "cut by the decoder");
        // Cut and cleaned: only the cut is said.
        s.key(Key::Ctrl('u'));
        s.key(Key::Paste {
            text: Zeroizing::new("z".into()),
            cut: true,
            cleaned: true,
        });
        assert_eq!(s.output_len(), before + 3);
    }
}
