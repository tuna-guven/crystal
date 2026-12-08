//! Tests of `shell` (`super`), in a file of their own so
//! the code file stays short (step AR10).

use std::ffi::OsString;

use super::*;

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
        shown
            .iter()
            .any(|l| l == crate::screens::editor::PASTE_CLEANED),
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
