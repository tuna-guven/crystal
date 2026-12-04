//! Crystal: an encrypted Markdown vault in a terminal shell.
//!
//! See the book in docs/ (docs/SUMMARY.md) for the architecture and threat
//! model. The whole program lives in this library; src/main.rs only calls
//! [`run`]. The library exists so the fuzz targets (fuzz/) can reach the
//! parsers; it exports nothing else, so every module stays private and
//! dead code is still reported.

// The real program has no unsafe code, and nothing can switch this off.
#![cfg_attr(not(test), forbid(unsafe_code))]
// Test builds only: still an error by default, but a #[cfg(test)] function
// that checks memory (zeroization) may allow it, with a SAFETY comment.
#![cfg_attr(test, deny(unsafe_code))]

mod app;
mod cli;
mod commands;
mod crypto;
mod editor;
mod harden;
/// Property tests at every trust boundary (step AR5).
#[cfg(test)]
mod hostile_input;
mod init;
mod md;
mod model;
mod notes;
mod pager;
mod passwd;
mod rm;
mod search;
mod session;
mod settings;
mod shell;
mod sys;
mod term;
mod ui;
mod unlock;
mod vault;

/// The fuzz targets' entry points; only in cargo-fuzz builds (fuzz/).
#[cfg(fuzzing)]
pub mod fuzz;

use std::error::Error;
use std::os::fd::AsFd;
use std::process::ExitCode;

/// The program: startup (docs/design/startup.md), then the session.
/// Called by src/main.rs, and by nothing else.
pub fn run() -> ExitCode {
    harden::install_panic_hook();
    match startup() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            print_error(&*e);
            ExitCode::FAILURE
        }
    }
}

/// One of the two places allowed to write to stderr (clippy.toml); the
/// other is the panic hook. Error types hold only fixed text and errnos.
#[expect(clippy::disallowed_macros, reason = "the single error line")]
fn print_error(e: &dyn Error) {
    eprintln!("crystal: {e}");
}

/// --help output: fixed text, so stdout is fine even when redirected.
#[expect(clippy::disallowed_macros, reason = "fixed usage text only")]
fn print_usage() {
    println!("{}", cli::USAGE);
}

/// The result line of `passwd` and `rm`: fixed text, never a name.
#[expect(clippy::disallowed_macros, reason = "fixed result text only")]
fn print_done(message: &dyn std::fmt::Display) {
    println!("{message}");
}

/// docs/design/startup.md, steps 2 onward. Each step fails closed.
/// Errors carry only step names and numbers, never note text.
fn startup() -> Result<(), Box<dyn Error>> {
    harden::lock_down_process()?;
    // Before Crystal opens any fd of its own.
    harden::refuse_inherited_fds()?;
    // Step 3: the environment is read only through harden::env_var (below).
    harden::lock_memory()?;
    let tty = term::Tty::open()?;
    let args = match cli::parse(std::env::args_os().skip(1))? {
        cli::Command::Help => {
            print_usage();
            return Ok(());
        }
        cli::Command::Run(args) => args,
        cli::Command::Init { name } => return init_vault(tty, &name),
        cli::Command::Passwd { name } => return passwd_vault(tty, &name),
        cli::Command::Rm { name } => return remove_vault(tty, &name),
    };
    let home = harden::env_var(harden::EnvVar::Home);
    // Step 7. Opening never creates the data directory (only `crystal
    // init` does); the vault itself is opened below, still in step 7.
    let data_dir = vault::DataDir::open(home.as_deref())?;
    let state_dir = vault::StateDir::open_or_create(home.as_deref())?;
    // Last, so every earlier error prints on the normal screen. Dropped when
    // startup returns, before main prints any error.
    let signals = term::Signals::register()?;
    let mut terminal = term::TerminalGuard::enter(tty)?;
    #[cfg(debug_assertions)]
    if let Some(kind) = args.crash_for_test {
        crash_for_test(kind);
    }
    #[cfg(debug_assertions)]
    if let Some(kind) = args.prompt_for_test {
        let pass = match kind {
            cli::PromptKind::Read => terminal.read_passphrase(&signals, PROMPT)?,
        };
        // Leave the alternate screen first, so the line stays visible.
        drop(terminal);
        print_len_for_test(pass.len_for_test());
        return Ok(());
    }
    #[cfg(debug_assertions)]
    if args.skip_unlock_for_test {
        terminal.run_until_exit(&signals)?;
        return Ok(());
    }

    // Step 7, last part: the vault directory, checked before the prompt
    // so a mistyped name fails at once. Closing the data directory leaves
    // no fd to the other vaults.
    let mut vault_dir = unlock::open_vault_dir(&data_dir, &args.name)?;
    drop(data_dir);
    // Steps 8 and 9 (decision 0059): from here on Crystal reaches only
    // this vault and the state directory, before any passphrase is read.
    #[cfg(debug_assertions)]
    if args.hide_landlock_for_test {
        harden::hide_landlock_for_test()?;
    }
    #[cfg(debug_assertions)]
    if let Some(check) = args.sandbox_check_for_test {
        return sandbox_check_for_test(check, &vault_dir, &state_dir, terminal, &signals);
    }
    harden::enter_sandbox(vault_dir.fd().as_fd(), state_dir.fd().as_fd())?;
    // Steps 10 and 11: unlock, inside the sandbox.
    let mut state_dir = state_dir;
    // Each turn unlocks and runs a session; `lock` ends the session, which
    // gives back only the two directory handles, and the next turn shows
    // the lock screen (decision 0048).
    let mut locked: Option<app::LockReason> = None;
    loop {
        let unlocked = match locked {
            // At start, as on the lock screen, a wrong passphrase asks
            // again (decision 0084); leaving the prompt ends Crystal with
            // "cancelled" (or "the terminal closed"), as before.
            None => ask_until_unlocked(
                &mut terminal,
                &signals,
                &vault_dir,
                &args.name,
                &state_dir,
                welcome_screen,
            )??,
            Some(reason) => {
                let again = ask_until_unlocked(
                    &mut terminal,
                    &signals,
                    &vault_dir,
                    &args.name,
                    &state_dir,
                    |note| lock_screen(reason_line(reason), note),
                )?;
                let Ok(unlocked) = again else {
                    return Ok(());
                };
                unlocked
            }
        };
        match run_unlocked(
            &mut terminal,
            &signals,
            &args,
            unlocked,
            vault_dir,
            state_dir,
        )? {
            Some((session, reason)) => {
                (vault_dir, state_dir) = session.into_dirs();
                // Everything from the vault is wiped by now: only then
                // does a SIGTSTP stop the process (decision 0048).
                if let app::LockReason::Suspended(_) = reason {
                    terminal.suspend()?;
                }
                locked = Some(reason);
            }
            None => return Ok(()),
        }
    }
}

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
fn welcome_screen(note: &str) -> String {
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
fn reason_line(reason: app::LockReason) -> &'static str {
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
const WRONG_PASSPHRASE: &str = "Wrong passphrase; try again.";

/// The lock screen: the cow, why Crystal locked, a note (a wrong
/// passphrase, or blank) and the prompt.
fn lock_screen(reason: &str, note: &str) -> String {
    cow_screen(&LOCKED_BALLOON, &[reason, note, PROMPT])
}

/// At start and after a lock (decisions 0048, 0084): asks on `screen`
/// (given a note, blank at first) until the passphrase opens the vault; a
/// wrong one asks again with `WRONG_PASSPHRASE` (each try costs scrypt's
/// seconds, which is the only limit that matters: a copy of identity.age
/// can be guessed offline without Crystal). The inner `Err` when the user
/// leaves: `Cancelled` (Esc, Ctrl+C, an exit signal) or `Closed`; at start
/// it is Crystal's error, after a lock a quiet exit. Any other failure (a
/// vault that is damaged, swapped or older) ends Crystal with its error:
/// only a wrong passphrase is retried. unlock wipes each passphrase as
/// soon as identity.age is open, or failed to open.
fn ask_until_unlocked(
    terminal: &mut term::TerminalGuard,
    signals: &term::Signals,
    vault_dir: &vault::vault_dir::VaultDir,
    name: &vault::VaultName,
    state_dir: &vault::StateDir,
    screen: impl Fn(&str) -> String,
) -> Result<Result<unlock::Unlocked, term::PromptError>, Box<dyn Error>> {
    let mut note = "";
    loop {
        let pass = match terminal.read_passphrase(signals, &screen(note)) {
            Ok(pass) => pass,
            Err(left @ (term::PromptError::Cancelled | term::PromptError::Closed)) => {
                return Ok(Err(left));
            }
            Err(e) => return Err(e.into()),
        };
        match unlock::unlock(vault_dir, name, pass, state_dir) {
            Ok(unlocked) => return Ok(Ok(unlocked)),
            Err(unlock::UnlockError::Identity(crypto::CryptoError::WrongPassphrase)) => {
                note = WRONG_PASSPHRASE;
            }
            Err(e) => return Err(e.into()),
        }
    }
}

/// An unlocked vault's session: the restore question, the shell and the
/// app. Returns the session and why it locked, for its directory handles
/// and the lock screen; `None`
/// when Crystal exits. The shell (scrollback, history) is dropped here
/// either way, and with it everything shown (all wiped).
fn run_unlocked(
    terminal: &mut term::TerminalGuard,
    signals: &term::Signals,
    args: &cli::RunArgs,
    unlocked: unlock::Unlocked,
    vault_dir: vault::vault_dir::VaultDir,
    state_dir: vault::StateDir,
) -> Result<Option<(session::Session, app::LockReason)>, Box<dyn Error>> {
    // An older vault than this device has seen: restored, or put back by
    // someone else. Only the word `restore` accepts it (decision 0036);
    // anything else drops the notes and changes nothing.
    // Auto-lock's limit (decision 0048); the debug-only flag shortens it
    // for the pty tests.
    #[cfg(debug_assertions)]
    let idle = args
        .lock_after_for_test
        .map_or(app::AUTO_LOCK, std::time::Duration::from_secs);
    #[cfg(not(debug_assertions))]
    let idle = app::AUTO_LOCK;
    let restored = if let Some(older) = unlocked.older {
        // The decrypted vault waits behind the question: with no key for
        // `idle`, Crystal quits and wipes it, accepting nothing.
        confirm_restore(terminal, signals, older, Some(idle))?;
        unlock::accept_restore(&state_dir, unlocked.contents.vault_id, older)?;
        "\nThe restored vault was accepted: rollback detection starts again from it."
    } else {
        ""
    };

    // The shell (decision 0033).
    let first = if unlocked.pinned == vault::pin::Pinned::New
        || unlocked.seen == vault::generation::Seen::FirstUse
    {
        "\nFirst unlock of this vault on this device: it is pinned to its name, and rollback \
         detection starts now."
    } else {
        ""
    };
    let mut shell = shell::Shell::new(&args.name);
    #[cfg_attr(not(debug_assertions), expect(unused_mut, reason = "debug test hook"))]
    let mut contents = unlocked.contents;
    #[cfg(debug_assertions)]
    if args.demo_notes_for_test {
        demo_notes_for_test(&mut contents);
    }
    #[cfg(debug_assertions)]
    let demo = args.demo_notes_for_test;
    #[cfg(not(debug_assertions))]
    let demo = false;
    let mut session = session::Session::new(
        vault_dir,
        state_dir,
        unlocked.recipient,
        unlocked.stamp,
        notes::Notes::new(contents),
    );
    shell.set_names(app::names(session.notes()));
    let count = session.notes().len();
    shell.print(
        &format!("{count} notes unlocked.{first}{restored}"),
        ui::grid::Style::PLAIN,
    );
    shell.print("Type help for the commands.", ui::grid::Style::PLAIN);
    let outcome = app::run(terminal, signals, &mut shell, &mut session, demo, idle)?;
    drop(shell);
    match outcome {
        app::Outcome::Lock(reason) => Ok(Some((session, reason))),
        // The notes, the recipient and the vault and state fds.
        app::Outcome::Quit => Ok(None),
    }
}

const PROMPT: &str = "Passphrase: ";
/// The screen around a new passphrase (decision 0097).
const NEW_CODE_BEFORE: &str = "The passphrase for this vault, made by Crystal:\r\n\r\n    ";
const NEW_CODE_AFTER: &str = "\r\n\r\nStore it in your password manager now: it is the only \
                              way into the vault,\r\nand it is not shown again. When typed, case \
                              does not matter and spaces may replace hyphens.\r\n\r\nEnter continues; Esc \
                              cancels and changes nothing.";

/// A new passphrase (decision 0097): generated, then shown until Enter,
/// for at most the auto-lock time. Esc, or no Enter in time, ends the
/// command before anything is written.
fn new_passphrase(
    terminal: &mut term::TerminalGuard,
    signals: &term::Signals,
) -> Result<crypto::Passphrase, Box<dyn Error>> {
    let code = crypto::Passphrase::generate()
        .map_err(|errno| format!("cannot generate a passphrase ({errno})"))?;
    match terminal.show_new_passphrase(
        signals,
        NEW_CODE_BEFORE,
        &code,
        NEW_CODE_AFTER,
        app::AUTO_LOCK,
    ) {
        Ok(()) => Ok(code),
        Err(term::PromptError::TimedOut) => Err(NOT_SET_IN_TIME.into()),
        Err(e) => Err(e.into()),
    }
}

const NOT_SET_IN_TIME: &str =
    "no Enter within 5 minutes: the new passphrase was wiped and nothing was changed";

/// For an error after `passwd` showed the new passphrase but before it was
/// set: says so, so the new one is not stored in place of the old.
fn not_changed(e: impl Into<Box<dyn Error>>) -> Box<dyn Error> {
    let e = e.into();
    format!(
        "{e}; the passphrase was not changed: the old one still opens the vault, and the new \
         one shown is void"
    )
    .into()
}

/// HOME, which the data and state directory checks require to be set and
/// absolute.
fn home_dir() -> Result<std::ffi::OsString, Box<dyn Error>> {
    harden::env_var(harden::EnvVar::Home).ok_or_else(|| "HOME is unset".into())
}

/// `crystal init NAME`: create a vault in ~/.crystal, then exit
/// (docs/design/storage.md, "Key design"). The name is checked first; then
/// the new passphrase is generated and shown; only then is anything
/// created, and a failure removes it again.
fn init_vault(tty: term::Tty, name: &vault::VaultName) -> Result<(), Box<dyn Error>> {
    let home = home_dir()?;
    let data_dir = vault::DataDir::create(Some(&home))?;
    let state_dir = vault::StateDir::open_or_create(Some(&home))?;
    let plan = init::plan(&data_dir, name)?;

    let signals = term::Signals::register()?;
    let mut terminal = term::TerminalGuard::enter(tty)?;
    let pass = new_passphrase(&mut terminal, &signals)?;
    drop(terminal);
    init::create(plan, name, &pass, &data_dir, &state_dir)?;
    Ok(())
}

/// `crystal passwd NAME` (decision 0065): a new passphrase and a new vault
/// key. The current passphrase is asked and checked (decision 0097) and
/// the new one shown first, inside the sandbox, so no decrypted vault
/// waits on a prompt and no new one is shown for a wrong one; then the
/// vault is unlocked as at `crystal unlock` (pin, counter, and the
/// `restore` question for an older vault) and moved to the new key in
/// three crash-safe writes (src/passwd.rs).
fn passwd_vault(tty: term::Tty, name: &vault::VaultName) -> Result<(), Box<dyn Error>> {
    let home = home_dir()?;
    let data_dir = vault::DataDir::open(Some(&home))?;
    let state_dir = vault::StateDir::open_or_create(Some(&home))?;
    // As at unlock: a mistyped name or a sync conflict copy fails before
    // any prompt, and no fd to the other vaults stays open.
    let mut vault_dir = unlock::open_vault_dir(&data_dir, name)?;
    drop(data_dir);

    let signals = term::Signals::register()?;
    let mut terminal = term::TerminalGuard::enter(tty)?;
    // Decision 0059: the sandbox before the first prompt. identity.age and
    // vault.age are parsed, and rewritten, beneath the vault directory.
    harden::enter_sandbox(vault_dir.fd().as_fd(), state_dir.fd().as_fd())?;
    let current = terminal.read_passphrase(&signals, PROMPT)?;
    unlock::check_passphrase(&vault_dir, &current)?;
    let new = new_passphrase(&mut terminal, &signals)?;
    // From here every failure says the new passphrase was not set; Rekey's
    // own errors say which passphrase opens the vault.
    let unlocked = unlock::unlock(&vault_dir, name, current, &state_dir).map_err(not_changed)?;
    if let Some(older) = unlocked.older {
        // The decrypted vault waits behind the question: with no key for
        // the auto-lock time, Crystal quits and wipes it, changing nothing.
        confirm_restore(&mut terminal, &signals, older, Some(app::AUTO_LOCK))
            .map_err(not_changed)?;
        unlock::accept_restore(&state_dir, unlocked.contents.vault_id, older)
            .map_err(not_changed)?;
    }
    drop(terminal);
    passwd::Rekey::new(
        &mut vault_dir,
        &state_dir,
        unlocked.contents,
        unlocked.recipient,
        unlocked.stamp,
    )?
    .run(&new)?;
    print_done(
        &"The passphrase and the vault key were changed. Copies of the old identity.age (in \
          backups, on other devices) open nothing saved from now on; older copies of vault.age \
          still open with the old passphrase.",
    );
    Ok(())
}

/// Asks whether an older vault is a restore; anything but `restore` is a
/// refusal, and nothing has been changed yet. `limit`: see
/// `read_public_line`.
fn confirm_restore(
    terminal: &mut term::TerminalGuard,
    signals: &term::Signals,
    older: vault::generation::Older,
    limit: Option<std::time::Duration>,
) -> Result<(), Box<dyn Error>> {
    let answer = terminal.read_public_line(signals, &unlock::restore_prompt(older), limit)?;
    if answer.as_str() == unlock::RESTORE_WORD {
        Ok(())
    } else {
        Err(unlock::UnlockError::NotRestored.into())
    }
}

/// `crystal rm NAME`: delete a vault for good once its name is typed again
/// (decision 0078).
fn remove_vault(tty: term::Tty, name: &vault::VaultName) -> Result<(), Box<dyn Error>> {
    let home = home_dir()?;
    let data_dir = vault::DataDir::open(Some(&home))?;
    let state_dir = vault::StateDir::open_or_create(Some(&home))?;
    // Checked before the prompt, so a mistyped name fails at once.
    drop(vault::vault_dir::VaultDir::open_for_removal(
        &data_dir, name,
    )?);

    let signals = term::Signals::register()?;
    let mut terminal = term::TerminalGuard::enter(tty)?;
    let typed = terminal.read_public_line(&signals, rm::CONFIRM_PROMPT, None)?;
    drop(terminal);
    if typed.as_str() != name.as_str() {
        return Err(rm::RmError::NotConfirmed.into());
    }
    let removed = rm::remove(&data_dir, &state_dir, name)?;
    print_done(&removed);
    Ok(())
}

/// Debug builds only: notes for the tests through the binary, in memory
/// only (`--demo-notes-for-test`). One of them is hostile; `links` holds
/// one clickable link and two refused ones (decision 0054); `todo` is a
/// text note, which `edit` no longer creates (decision 0038).
#[cfg(debug_assertions)]
fn demo_notes_for_test(contents: &mut vault::codec::VaultContents) {
    let text = |s: &str| model::NoteText::from_zeroizing(zeroize::Zeroizing::new(s.to_owned()));
    let notes = [
        (
            "",
            "welcome",
            "# Welcome\n\nSee [[guide#Keys]] and #demo.\n\nsecret-demo-text",
        ),
        ("docs", "guide", "# Guide\n\n## Keys\n\nPress q. ^keys"),
        (
            "",
            "hostile",
            "a\u{1b}]52;c;ZXZpbA==\u{7}b \u{1b}[2J \u{202E}z",
        ),
        (
            "",
            "links",
            "# Links\n\n[good](https://example.org/ok) and \
             [bad](https://example.org/&#27;]8;;https://evil.example&#7;) and \
             [local](file:///etc/passwd)",
        ),
        ("", "todo.txt", ""),
    ];
    for (i, (folder, title, body)) in notes.into_iter().enumerate() {
        contents.notes.push(model::Note {
            id: model::NoteId::from_bytes([u8::try_from(i).unwrap_or(0) + 1; 16]),
            folder: text(folder),
            title: text(title),
            created: 0,
            modified: 0,
            body: text(body),
        });
    }
}

/// Debug builds only: the prompt tests check the length of what was
/// entered. Never the content.
#[cfg(debug_assertions)]
#[expect(clippy::disallowed_macros, reason = "debug-only test output, a number")]
fn print_len_for_test(len: usize) {
    println!("len={len}");
}

/// Debug builds only: enter the sandbox (or Landlock alone, for the
/// `landlock-*` checks) as before a real unlock, try the one forbidden
/// action `check` names and print the outcome (tests/sandbox.rs;
/// docs/design/sandboxing.md, section 9). The parent's pid is read
/// first: `getppid` is not allowed inside the sandbox.
#[cfg(debug_assertions)]
fn sandbox_check_for_test(
    check: cli::SandboxCheck,
    vault_dir: &vault::vault_dir::VaultDir,
    state_dir: &vault::StateDir,
    mut terminal: term::TerminalGuard,
    signals: &term::Signals,
) -> Result<(), Box<dyn Error>> {
    let parent = rustix::process::getppid();
    let (vault, state) = (vault_dir.fd().as_fd(), state_dir.fd().as_fd());
    if check.landlock_only() {
        harden::enter_landlock_only_for_test(vault, state)?;
    } else {
        harden::enter_sandbox(vault, state)?;
    }
    if check == cli::SandboxCheck::Wait {
        terminal.run_until_exit(signals)?;
        return Ok(());
    }
    let outcome = try_forbidden_for_test(check, parent);
    // Leave the alternate screen first, so the line stays visible.
    drop(terminal);
    print_sandbox_check_for_test(&outcome);
    Ok(())
}

/// Debug builds only: the forbidden action itself. `Ok` means the sandbox
/// allowed it, which the tests treat as a failure; the seccomp checks
/// never return, the process dies by `SIGSYS`. Files are opened with
/// rustix's `openat`, as everywhere in Crystal: std's `File::open` makes
/// musl call the old `open` syscall, which seccomp kills before Landlock
/// could answer.
#[cfg(debug_assertions)]
fn try_forbidden_for_test(
    check: cli::SandboxCheck,
    parent: Option<rustix::process::Pid>,
) -> std::io::Result<()> {
    use cli::SandboxCheck as C;
    use rustix::fs::{CWD, Mode, OFlags, openat};
    use std::os::fd::AsFd;
    use std::os::unix::process::CommandExt;
    let home = std::path::PathBuf::from(harden::env_var(harden::EnvVar::Home).unwrap_or_default());
    let vault = home.join(".crystal/diary");
    let read = OFlags::RDONLY | OFlags::CLOEXEC;
    let create = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
    let owner = Mode::RUSR | Mode::WUSR;
    match check {
        C::ReadOutside => Ok(openat(CWD, home.join(".ssh/id_ed25519"), read, owner).map(drop)?),
        C::WriteOutside => Ok(openat(CWD, home.join("outside"), create, owner).map(drop)?),
        C::OtherVault => {
            let other = home.join(".crystal/other/VERSION");
            Ok(openat(CWD, other, read, owner).map(drop)?)
        }
        C::Socket | C::LandlockTcp => std::net::TcpStream::connect(("127.0.0.1", 9)).map(drop),
        C::LandlockUdp => std::net::UdpSocket::bind(("127.0.0.1", 0)).map(drop),
        C::Socketpair => std::os::unix::net::UnixStream::pair().map(drop),
        C::Thread => std::thread::Builder::new().spawn(|| ()).map(drop),
        C::Memfd => {
            let flags = rustix::fs::MemfdFlags::CLOEXEC;
            Ok(rustix::fs::memfd_create("crystal-check", flags).map(drop)?)
        }
        C::Mkdir | C::LandlockMkdir => Ok(rustix::fs::mkdirat(CWD, vault.join("sub"), owner)?),
        C::Ioctl => {
            #[expect(
                clippy::disallowed_methods,
                reason = "debug-only: an fd of the terminal"
            )]
            let stdin = std::io::stdin();
            Ok(rustix::io::ioctl_fionbio(stdin.as_fd(), false)?)
        }
        C::KillParent | C::LandlockKillParent => {
            let parent = parent.ok_or(std::io::ErrorKind::NotFound)?;
            let signal = rustix::process::Signal::CONT;
            Ok(rustix::process::kill_process(parent, signal)?)
        }
        // exec returns only on failure.
        C::Exec | C::LandlockExec => Err(std::process::Command::new("/usr/bin/true").exec()),
        C::LandlockUnix => std::os::unix::net::UnixStream::connect(home.join("sock")).map(drop),
        // Handled by the caller: it needs the terminal.
        C::Wait => Ok(()),
    }
}

/// Debug builds only: the outcome of a sandbox check, an errno at most.
#[cfg(debug_assertions)]
#[expect(clippy::disallowed_macros, reason = "debug-only test output, an errno")]
fn print_sandbox_check_for_test(outcome: &std::io::Result<()>) {
    match outcome {
        Ok(()) => println!("sandbox-check: ALLOWED"),
        Err(e) => println!(
            "sandbox-check: denied errno={}",
            e.raw_os_error().unwrap_or(0)
        ),
    }
}

/// Debug builds only: the abrupt exits tests/startup.rs checks. Every
/// message is formatted with a fake secret held at runtime, as note text
/// would be, and must never be printed (decision 0096 shows only literal
/// messages).
#[cfg(debug_assertions)]
fn crash_for_test(kind: cli::CrashKind) {
    let note = std::hint::black_box(String::from("hunter2"));
    match kind {
        cli::CrashKind::Panic => panic!("forced test panic with note text: {note}"),
        cli::CrashKind::PanicInDrop => {
            struct PanicOnDrop(String);
            impl Drop for PanicOnDrop {
                fn drop(&mut self) {
                    panic!("panic in Drop with note text: {}", self.0);
                }
            }
            let _dropped_while_unwinding = PanicOnDrop(note.clone());
            panic!("forced test panic with note text: {note}");
        }
        cli::CrashKind::StackOverflow => {
            std::hint::black_box(recurse_forever(0));
        }
    }
}

/// black_box keeps the compiler from turning the recursion into a loop.
#[cfg(debug_assertions)]
#[expect(unconditional_recursion, reason = "the point: overflow the stack")]
fn recurse_forever(depth: u64) -> u64 {
    let frame = std::hint::black_box([depth; 64]);
    recurse_forever(frame[0] + 1) + frame[1]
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
