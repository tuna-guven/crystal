//! The welcome and lock screens (decisions 0048, 0058, 0084): the cow, a
//! line for why Crystal locked, a note after a wrong passphrase, and the
//! prompt. Fixed text only, written to the terminal as is: nothing from
//! the vault is shown before unlock or while locked.

use super::PROMPT;
use crate::screens::app;

/// The cow of the welcome and lock screens (cowsay's default cow, GPL
/// like Crystal; decision 0048). Fixed text: nothing from the vault is
/// shown before unlock or while locked.
const COW: [&str; 5] = [
    r"        \   (__)",
    r"         \  (oo)\_______",
    r"            (__)\       )\/\",
    r"                ||----w |",
    r"                ||     ||",
];

/// The cow's speech balloon on the lock screen.
const LOCKED_BALLOON: [&str; 4] = [
    r" ____________________________________",
    r"/ I locked your vault to protect you \",
    r"\ while you were away.               /",
    r" ------------------------------------",
];

/// The cow's speech balloon at `crystal unlock` (decision 0058).
const WELCOME_BALLOON: [&str; 3] = [
    r" _____________________",
    r"< Welcome to Crystal! >",
    r" ---------------------",
];

/// A cow screen (decision 0058): `balloon` over the cow, a blank line,
/// then `lines`, the prompt last, all at the top left. Raw mode: lines
/// end in CR LF, none after the prompt.
fn cow_screen(balloon: &[&str], lines: &[&str]) -> String {
    let mut screen = String::new();
    for line in balloon.iter().chain(&COW) {
        screen.push_str(line);
        screen.push_str("\r\n");
    }
    for line in lines {
        screen.push_str("\r\n");
        screen.push_str(line);
    }
    screen
}

/// The first unlock's screen: the welcome cow, after a wrong passphrase
/// a note, and the prompt.
pub(super) fn welcome_screen(note: &str) -> String {
    if note.is_empty() {
        cow_screen(&WELCOME_BALLOON, &[PROMPT])
    } else {
        cow_screen(&WELCOME_BALLOON, &[note, PROMPT])
    }
}

const LOCKED_BY_COMMAND: &str =
    "Locked by the lock command; notes, history and clipboard were wiped from memory.";
const LOCKED_IDLE: &str = "Locked after 5 minutes idle; notes and history were wiped from memory.";
const LOCKED_IDLE_SAVED: &str = "Locked after 5 minutes idle; your unsaved edits were saved first.";
const LOCKED_SUSPENDED: &str =
    "Locked when Crystal was suspended; notes and history were wiped from memory.";
const LOCKED_SUSPENDED_SAVED: &str =
    "Locked when Crystal was suspended; your unsaved edits were saved first.";
const LOCKED_SUSPENDED_LOST: &str =
    "Locked when suspended. Your edits could NOT be saved: they are lost.";
const LOCKED_IDLE_LOST: &str =
    "Locked after 5 minutes idle. Your edits could NOT be saved: they are lost.";

/// The lock screen's line for why Crystal locked.
pub(super) fn reason_line(reason: app::LockReason) -> &'static str {
    match reason {
        app::LockReason::Command => LOCKED_BY_COMMAND,
        app::LockReason::Idle(app::Edits::None) => LOCKED_IDLE,
        app::LockReason::Idle(app::Edits::Saved) => LOCKED_IDLE_SAVED,
        app::LockReason::Idle(app::Edits::Lost) => LOCKED_IDLE_LOST,
        app::LockReason::Suspended(app::Edits::None) => LOCKED_SUSPENDED,
        app::LockReason::Suspended(app::Edits::Saved) => LOCKED_SUSPENDED_SAVED,
        app::LockReason::Suspended(app::Edits::Lost) => LOCKED_SUSPENDED_LOST,
    }
}
pub(super) const WRONG_PASSPHRASE: &str = "Wrong passphrase; try again.";

/// The lock screen: the cow, why Crystal locked, a note (a wrong
/// passphrase, or blank) and the prompt.
pub(super) fn lock_screen(reason: &str, note: &str) -> String {
    cow_screen(&LOCKED_BALLOON, &[reason, note, PROMPT])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lock screen is written to the terminal as is, not through the
    /// grid: only printable ASCII and CR LF, no line wider than 80
    /// columns, the cow first and the prompt last.
    #[test]
    fn lock_screen_is_plain_fixed_text() {
        let reasons = [
            app::LockReason::Command,
            app::LockReason::Idle(app::Edits::None),
            app::LockReason::Idle(app::Edits::Saved),
            app::LockReason::Idle(app::Edits::Lost),
            app::LockReason::Suspended(app::Edits::None),
            app::LockReason::Suspended(app::Edits::Saved),
            app::LockReason::Suspended(app::Edits::Lost),
        ];
        let tries = reasons
            .into_iter()
            .flat_map(|r| [(r, ""), (r, WRONG_PASSPHRASE)]);
        for (reason, note) in tries {
            let line = reason_line(reason);
            let screen = lock_screen(line, note);
            assert!(
                screen
                    .bytes()
                    .all(|b| (0x20..0x7f).contains(&b) || b == b'\r' || b == b'\n'),
                "{screen:?}"
            );
            assert!(screen.split("\r\n").all(|line| line.len() <= 80));
            assert!(!screen.replace("\r\n", "").contains(['\r', '\n']));
            assert!(screen.starts_with(LOCKED_BALLOON[0]));
            assert!(screen.ends_with(PROMPT));
            assert!(screen.contains(line));
            assert_eq!(screen.contains(WRONG_PASSPHRASE), !note.is_empty());
        }
    }

    // The welcome screen (decision 0058): plain printable ASCII within 80
    // columns, the balloon closed at the top, the prompt last.
    #[test]
    fn welcome_screen() {
        let screen = super::welcome_screen("");
        assert!(
            screen
                .bytes()
                .all(|b| (0x20..0x7f).contains(&b) || b == b'\r' || b == b'\n'),
            "{screen:?}"
        );
        assert!(screen.split("\r\n").all(|line| line.len() <= 80));
        assert!(screen.contains("< Welcome to Crystal! >"));
        assert!(screen.ends_with("||\r\n\r\nPassphrase: "));
        // After a wrong passphrase (decision 0084): the note, then the prompt.
        let again = super::welcome_screen(WRONG_PASSPHRASE);
        assert!(again.ends_with("||\r\n\r\nWrong passphrase; try again.\r\nPassphrase: "));
    }

    // Both cow screens start at the top left: the balloon on the first
    // row with no padding, each line below the cow unpadded too.
    #[test]
    fn cow_screens_are_at_the_top_left() {
        let welcome = super::welcome_screen("");
        let rows: Vec<&str> = welcome.split("\r\n").collect();
        assert_eq!(rows.len(), 10);
        assert_eq!(rows[0], WELCOME_BALLOON[0]);
        assert_eq!(rows[3], COW[0]);
        assert_eq!(rows[8], "");
        assert_eq!(rows[9], PROMPT);

        // A blank note stays an empty row.
        let lock = lock_screen(LOCKED_BY_COMMAND, "");
        let rows: Vec<&str> = lock.split("\r\n").collect();
        assert_eq!(rows.len(), 13);
        assert_eq!(rows[0], LOCKED_BALLOON[0]);
        assert_eq!(rows[4], COW[0]);
        assert_eq!(rows[9], "");
        assert_eq!(rows[10], LOCKED_BY_COMMAND);
        assert_eq!(rows[11], "");
        assert_eq!(rows[12], PROMPT);
    }

    // Each balloon is closed: top and bottom borders as wide as the
    // text lines between them.
    #[test]
    fn balloons_are_closed() {
        for balloon in [&LOCKED_BALLOON[..], &WELCOME_BALLOON[..]] {
            let (top, rest) = balloon.split_first().unwrap();
            let (bottom, text) = rest.split_last().unwrap();
            let width = text[0].len() - 2;
            assert_eq!(*top, format!(" {}", "_".repeat(width)));
            assert_eq!(*bottom, format!(" {}", "-".repeat(width)));
            assert!(text.iter().all(|line| line.len() == width + 2));
        }
    }
}
