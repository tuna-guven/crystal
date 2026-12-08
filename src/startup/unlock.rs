//! Startup steps 10 and 11, unlock (docs/design/startup.md): the vault's passphrase
//! opens its `identity.age`, which opens `vault.age`. The vault must be the
//! one pinned to its name on this device, and not older than the newest
//! version seen here. Every check fails closed; no message names a note, a
//! vault or a key.

// Decision 0093: an age error passes through here on its way to the
// user, and none may be dropped unseen (`let _ =`, `.ok();`).
#![cfg_attr(
    not(test),
    deny(clippy::let_underscore_must_use, clippy::unused_result_ok)
)]

use std::fmt;

use rustix::fs::{Dir, Mode, OFlags, openat};
use rustix::io::Errno;

use crate::storage::crypto::{self, CryptoError, Passphrase, VaultIdentity, VaultRecipient};
use crate::storage::vault::codec::VaultContents;
use crate::storage::vault::format::{
    self, IDENTITY_FILE, MAX_IDENTITY_FILE, VAULT_FILE, VaultError,
};
use crate::storage::vault::generation::{self, Counter, GenError, Older, Seen};
use crate::storage::vault::pin::{self, PinError, Pinned};
use crate::storage::vault::public_file::{FileStamp, ReadError, read_bounded_with_stamp};
use crate::storage::vault::vault_dir::{OpenVaultError, VaultDir};
use crate::storage::vault::{DataDir, StateDir, VaultName};

/// Syncthing names a conflict copy `vault.sync-conflict-<date>-<time>-<id>.age`.
pub const CONFLICT_PREFIX: &[u8] = b"vault.sync-conflict-";
pub const CONFLICT_SUFFIX: &[u8] = b".age";

/// Why unlock stopped. Fixed text; never a name, path, title or key.
#[derive(Debug, PartialEq, Eq)]
pub enum UnlockError {
    Path(OpenVaultError),
    /// Which vault file, and why it could not be read.
    Read {
        file: &'static str,
        error: ReadError,
    },
    /// `identity.age` or `vault.age` is missing.
    MissingFile(&'static str),
    /// `identity.age` or `vault.age` is over its size limit.
    TooLarge(&'static str),
    Identity(CryptoError),
    Vault(VaultError),
    Pin(PinError),
    Generation(GenError),
    /// A sync conflict copy of `vault.age` is present. Crystal never
    /// merges (decision 0045): the user keeps one.
    SyncConflict,
    ListDir(Errno),
    /// An older vault was not accepted with `restore`.
    NotRestored,
}

impl fmt::Display for UnlockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Path(e) => e.fmt(f),
            Self::Read { file, error } => write!(f, "cannot read the vault's {file} ({error})"),
            Self::MissingFile(file) => write!(f, "the vault has no {file}"),
            Self::TooLarge(file) => write!(f, "the vault's {file} is too large"),
            Self::Identity(CryptoError::WrongPassphrase) => write!(
                f,
                "the vault's identity.age does not open with this passphrase"
            ),
            Self::Identity(e) => write!(f, "identity.age: {e}"),
            Self::Vault(e) => write!(f, "vault.age: {e}"),
            Self::Pin(e) => e.fmt(f),
            Self::Generation(e) => e.fmt(f),
            Self::SyncConflict => write!(
                f,
                "the vault has a sync conflict copy (vault.sync-conflict-*.age); keep one version \
                 and move the other out of the vault directory"
            ),
            Self::ListDir(errno) => write!(f, "cannot list the vault directory ({errno})"),
            Self::NotRestored => write!(f, "not restored; nothing was changed"),
        }
    }
}

impl std::error::Error for UnlockError {}

/// An unlocked vault. The caller keeps the vault and state fds open for
/// the session (the Landlock rule fds in Phase 6), and across a lock;
/// nothing else stays open.
pub struct Unlocked {
    pub contents: VaultContents,
    /// For saving; the identity itself is wiped before `unlock` returns.
    pub recipient: VaultRecipient,
    /// The `vault.age` that was decrypted: a save refuses to replace a
    /// different one (decision 0045).
    pub stamp: FileStamp,
    /// `New` on the first unlock of this vault on this device.
    pub pinned: Pinned,
    /// `FirstUse` when this device had no rollback counter for the vault.
    pub seen: Seen,
    /// The vault is older than this device's counter; until the user types
    /// `restore` (`restore_prompt`, `accept_restore`), nothing was changed.
    pub older: Option<Older>,
}

/// What must be typed to accept an older vault.
pub const RESTORE_WORD: &str = "restore";

/// The question for an older vault (decision 0036):
/// fixed text and two generation numbers.
pub fn restore_prompt(older: Older) -> String {
    format!(
        "This vault is older than the newest version this device has seen (generation {}, \
         last seen {}).\r\n\r\nIf you restored it from a backup, type restore to accept it; \
         rollback detection then starts again from this version.\r\nIf you did not restore \
         anything, someone may have put back an old copy: do not type restore.\r\n\r\nType \
         restore to accept: ",
        older.seen, older.stored
    )
}

/// The user typed `restore`: the vault's counter goes back to its
/// generation.
pub fn accept_restore(
    state: &StateDir,
    vault_id: crate::notes::model::VaultId,
    older: Older,
) -> Result<(), UnlockError> {
    generation::restore(state.fd(), Counter::Vault(vault_id), older)
        .map_err(UnlockError::Generation)
}

/// Opens the vault directory `name`. Before any prompt, so a mistyped
/// name fails at once.
pub fn open_vault_dir(data: &DataDir, name: &VaultName) -> Result<VaultDir, UnlockError> {
    let vault_dir = VaultDir::open(data, name).map_err(UnlockError::Path)?;
    if has_sync_conflict(&vault_dir)? {
        return Err(UnlockError::SyncConflict);
    }
    Ok(vault_dir)
}

/// Steps 10 and 11: open `identity.age` with `pass`, then wipe the passphrase;
/// decrypt `vault.age`; require the pinned `vault_id` (or pin it); check
/// and update the vault's counter. An older vault is not refused here: it
/// comes back with `older` set and the counter unchanged, for the user to
/// accept or not.
pub fn unlock(
    vault_dir: &VaultDir,
    name: &VaultName,
    pass: Passphrase,
    state: &StateDir,
) -> Result<Unlocked, UnlockError> {
    let identity = open_identity(&read(vault_dir, IDENTITY_FILE, MAX_IDENTITY_FILE)?.0, &pass)
        .map_err(UnlockError::Identity)?;
    // The passphrase has done its job: wipe it before the vault is read.
    drop(pass);
    let (ciphertext, stamp) = read(vault_dir, VAULT_FILE, crypto::MAX_CIPHERTEXT)?;
    let contents =
        format::open(&ciphertext, &identity, vault_dir.version()).map_err(UnlockError::Vault)?;
    // Saving needs only the recipient; the identity is wiped here.
    let recipient = identity.vault_recipient();
    drop(identity);
    let pinned = pin::check(state.fd(), name, &contents.vault_id).map_err(UnlockError::Pin)?;
    let (seen, older) = match generation::open_or_older(
        state.fd(),
        Counter::Vault(contents.vault_id),
        contents.generation,
    )
    .map_err(UnlockError::Generation)?
    {
        Ok(seen) => (seen, None),
        Err(older) => (Seen::Known, Some(older)),
    };
    Ok(Unlocked {
        contents,
        recipient,
        stamp,
        pinned,
        seen,
        older,
    })
}

/// Whether `pass` opens this vault's `identity.age`, which is wiped again
/// at once. For `crystal passwd`, before it shows the new passphrase: a
/// wrong current one then ends it before a new one is seen, and so before
/// it can be stored in place of the old (decision 0097). Nothing
/// decrypted waits on a prompt.
pub fn check_passphrase(vault_dir: &VaultDir, pass: &Passphrase) -> Result<(), UnlockError> {
    let file = read(vault_dir, IDENTITY_FILE, MAX_IDENTITY_FILE)?.0;
    open_identity(&file, pass)
        .map(drop)
        .map_err(UnlockError::Identity)
}

/// `file` from the vault directory, at most `max` bytes. read_bounded
/// reads one byte past `max` to show the file is longer.
fn read(
    vault_dir: &VaultDir,
    file: &'static str,
    max: usize,
) -> Result<(Vec<u8>, FileStamp), UnlockError> {
    let (bytes, stamp) = read_bounded_with_stamp(vault_dir.fd(), file, max)
        .map_err(|error| UnlockError::Read { file, error })?
        .ok_or(UnlockError::MissingFile(file))?;
    if bytes.len() > max {
        return Err(UnlockError::TooLarge(file));
    }
    Ok((bytes, stamp))
}

/// Opens `identity.age` with `pass` (decision 0097). Generated words
/// typed another way (other case, spaces or hyphens) are tried as
/// generated first; on a wrong passphrase the input as typed is tried too,
/// so any other passphrase (chosen by hand, or an older generated code)
/// still opens its vault. The second scrypt runs only then.
fn open_identity(file: &[u8], pass: &Passphrase) -> Result<VaultIdentity, CryptoError> {
    if let Some(code) = pass.normalized() {
        match VaultIdentity::open_with_passphrase(file, &code) {
            Err(CryptoError::WrongPassphrase) => {}
            opened => return opened,
        }
    }
    VaultIdentity::open_with_passphrase(file, pass)
}

/// Whether the vault directory holds a Syncthing conflict copy of
/// `vault.age`. Lists the directory through a fresh fd for `.`.
fn has_sync_conflict(vault_dir: &VaultDir) -> Result<bool, UnlockError> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let listing =
        openat(vault_dir.fd(), c".", flags, Mode::empty()).map_err(UnlockError::ListDir)?;
    for entry in Dir::new(listing).map_err(UnlockError::ListDir)? {
        let entry = entry.map_err(UnlockError::ListDir)?;
        if is_sync_conflict(entry.file_name().to_bytes()) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `vault.sync-conflict-*.age`.
pub fn is_sync_conflict(file: &[u8]) -> bool {
    file.starts_with(CONFLICT_PREFIX) && file.ends_with(CONFLICT_SUFFIX)
}

#[cfg(test)]
mod tests;
