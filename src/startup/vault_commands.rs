//! `crystal init`, `passwd` and `rm` at the terminal (decisions 0065,
//! 0078, 0097): the prompts and the new passphrase's screen around the
//! work done in `init`, `passwd` and `rm`. Each runs before or inside the
//! sandbox as its doc says, then Crystal exits.

use std::error::Error;
use std::os::fd::AsFd;

use super::{PROMPT, confirm_restore, init, passwd, rm, unlock};
use crate::os::{harden, term};
use crate::screens::app;
use crate::storage::{crypto, vault};

/// The result line of `passwd` and `rm`: fixed text, never a name.
#[expect(clippy::disallowed_macros, reason = "fixed result text only")]
fn print_done(message: &dyn std::fmt::Display) {
    println!("{message}");
}

/// The screen around a new passphrase (decision 0097).
const NEW_CODE_BEFORE: &str = "The passphrase for this vault, made by Crystal:\r\n\r\n    ";
const NEW_CODE_AFTER: &str = "\r\n\r\nStore it in your password manager now: it is the only \
                              way into the vault,\r\nand it is not shown again. When typed, case \
                              does not matter and hyphens may replace spaces.\r\n\r\nEnter continues; Esc \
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
pub(super) fn init_vault(tty: term::Tty, name: &vault::VaultName) -> Result<(), Box<dyn Error>> {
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
/// three crash-safe writes (src/startup/passwd.rs).
pub(super) fn passwd_vault(tty: term::Tty, name: &vault::VaultName) -> Result<(), Box<dyn Error>> {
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

/// `crystal rm NAME`: delete a vault for good once its name is typed again
/// (decision 0078).
pub(super) fn remove_vault(tty: term::Tty, name: &vault::VaultName) -> Result<(), Box<dyn Error>> {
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
