//! The program's order (docs/design/startup.md): `startup` runs steps 2
//! to 11 in order, each failing closed, then the unlocked session in
//! turns (each `lock` ends one; the lock screen asks again). Read this
//! file top to bottom first.
//!
//! - `cli`: the command line (startup step 6), which never carries
//!   secrets;
//! - `unlock`: steps 10 and 11, the passphrase opening `identity.age`, which
//!   opens `vault.age`, with the pin and rollback checks;
//! - `lock_screen`: the welcome and lock screens, fixed text only;
//! - `vault_commands`: `crystal init`, `passwd` and `rm` at the terminal,
//!   around the work done in `init`, `passwd` and `rm`;
//! - `test_hooks`: debug builds only, the hooks the tests in tests/ drive
//!   through the binary (never in a release).

// Visible to the whole crate, as when they sat at the crate root.
pub mod cli;
pub mod init;
pub mod passwd;
pub mod rm;
pub mod unlock;

// Startup's own parts.
mod lock_screen;
#[cfg(debug_assertions)]
mod test_hooks;
mod vault_commands;

use std::error::Error;
use std::os::fd::AsFd;

use crate::notes::{self, session};
use crate::os::{harden, term};
use crate::screens::{app, shell};
use crate::storage::{crypto, vault};
use crate::ui;
use lock_screen::{WRONG_PASSPHRASE, lock_screen, reason_line, welcome_screen};
#[cfg(debug_assertions)]
use test_hooks::{crash_for_test, demo_notes_for_test, print_len_for_test, sandbox_check_for_test};
use vault_commands::{init_vault, passwd_vault, remove_vault};

/// --help output: fixed text, so stdout is fine even when redirected.
#[expect(clippy::disallowed_macros, reason = "fixed usage text only")]
fn print_usage() {
    println!("{}", cli::USAGE);
}

/// docs/design/startup.md, steps 2 onward. Each step fails closed.
/// Errors carry only step names and numbers, never note text.
pub(super) fn startup() -> Result<(), Box<dyn Error>> {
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
        notes::index::Notes::new(contents),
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
