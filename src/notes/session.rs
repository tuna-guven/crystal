//! The open vault: its notes, and the one function that saves them
//! (decision 0045, "Saving"; docs/design/storage.md,
//! "Save sequence").
//!
//! A save writes the whole vault: generation + 1, seal to the recipient,
//! `vault::atomic_write`, then the rollback counter, then the indexes.
//! Before anything is written:
//!
//! - `vault.age` must still be the file unlock decrypted (its stamp),
//!   checked after sealing, the last step before anything is written. If
//!   Syncthing or a second Crystal replaced it, the save is refused and
//!   nothing is written; Crystal never merges two versions. The check
//!   cannot be atomic with the rename: a replacement landing between the
//!   two is overwritten.
//! - A directory whose `VERSION` still says format 1 gets `VERSION` 2
//!   first (decision 0034), so a crash between the
//!   two writes leaves a readable vault.
//!
//! A save that fails before the rename changes nothing on disk, and the
//! change is undone in memory too, so memory always matches the vault
//! (the editor keeps the text). Two failures come after the commit: the
//! directory sync and the rollback counter. Then the vault is saved, and
//! the error says so (`SaveError::is_saved`).

// Decision 0093: an age error passes through here on its way to the
// user, and none may be dropped unseen (`let _ =`, `.ok();`).
#![cfg_attr(
    not(test),
    deny(clippy::let_underscore_must_use, clippy::unused_result_ok)
)]

use std::fmt;

use rustix::io::Errno;
use zeroize::Zeroizing;

use crate::notes::index::Notes;
use crate::notes::model::{Note, NoteId, NoteText};
use crate::storage::crypto::VaultRecipient;
use crate::storage::vault::StateDir;
use crate::storage::vault::atomic::{FileName, Payload, Step, WriteError, atomic_write_stamped};
use crate::storage::vault::codec::FORMAT;
use crate::storage::vault::format::{self, VAULT_FILE, VaultError};
use crate::storage::vault::generation::{self, Counter, GenError};
use crate::storage::vault::public_file::{FileStamp, stamp};
use crate::storage::vault::vault_dir::VaultDir;

/// One change, saved at once.
pub enum Change {
    /// The editor's text for a note.
    Body { note: usize, text: NoteText },
    /// A new note (`edit` of a missing name), its name already checked. Every `[[link]]`
    /// the new name would capture or make ambiguous is rewritten in the
    /// same save, so it keeps leading where it did (`Notes::relinked`).
    New {
        folder: NoteText,
        title: NoteText,
        body: NoteText,
    },
    /// `mv`: a new name, its name already checked. Every `[[link]]` that
    /// led to the note, or that the new name would make ambiguous, is
    /// rewritten in the same save (`Notes::relinked`).
    Rename {
        note: usize,
        folder: NoteText,
        title: NoteText,
    },
    /// `rm`: the note is gone for good (no trash, decision 0078).
    Remove { note: usize },
}

/// Notes whose links a save rewrote: their old text and time.
type Bodies = Vec<(usize, NoteText, u64)>;

/// What undoes an applied change if the save fails.
enum Undo {
    Body {
        note: usize,
        text: NoteText,
        modified: u64,
    },
    New {
        bodies: Bodies,
    },
    Rename {
        note: usize,
        folder: NoteText,
        title: NoteText,
        modified: u64,
        bodies: Bodies,
    },
    Remove {
        note: usize,
        removed: Note,
    },
}

/// Why a save failed. Fixed messages and numbers only, never note text.
#[derive(Debug)]
pub enum SaveError {
    /// `vault.age` is not the file this session read.
    Changed,
    Stamp(Errno),
    NoSuchNote,
    Random(Errno),
    GenerationExhausted,
    Version(WriteError),
    Seal(VaultError),
    Write(WriteError),
    /// Saved, but the directory sync failed: may not survive a power loss.
    NotDurable(WriteError),
    /// Saved, but the rollback counter was not updated.
    Counter(GenError),
}

impl SaveError {
    /// Whether the change reached `vault.age` despite the error.
    pub fn is_saved(&self) -> bool {
        matches!(self, Self::NotDurable(_) | Self::Counter(_))
    }
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Changed => f.write_str(
                "not saved: vault.age changed on disk since it was opened (synced from another \
                 device?). Nothing was written. Your edits exist only in the editor and are lost \
                 when Crystal closes; open the vault again to see the other version",
            ),
            Self::Stamp(errno) => write!(f, "not saved: cannot look at vault.age ({errno})"),
            Self::NoSuchNote => f.write_str("not saved: that note no longer exists"),
            Self::Random(errno) => write!(f, "not saved: no random note id ({errno})"),
            Self::GenerationExhausted => f.write_str("not saved: the generation counter is full"),
            Self::Version(e) => write!(f, "not saved: VERSION: {e}"),
            Self::Seal(e) => write!(f, "not saved: {e}"),
            Self::Write(e) => write!(f, "not saved: vault.age: {e}"),
            // The counter waits for a durable rename: if a power loss undid
            // it, a counter ahead of the file would look like a rollback.
            Self::NotDurable(e) => write!(
                f,
                "saved, but {e}: it may not survive a power loss, so the rollback counter was \
                 not updated (the next unlock catches it up)"
            ),
            Self::Counter(e) => write!(f, "saved, but the rollback counter was not updated: {e}"),
        }
    }
}

impl std::error::Error for SaveError {}

/// An unlocked vault for the length of a session. No Debug: it holds the
/// notes and the recipient.
pub struct Session {
    vault_dir: VaultDir,
    state: StateDir,
    recipient: VaultRecipient,
    /// The `vault.age` on disk that matches the notes in memory.
    stamp: FileStamp,
    notes: Notes,
}

impl Session {
    /// From what `unlock::unlock` returned: `notes` are its contents with
    /// their indexes.
    pub fn new(
        vault_dir: VaultDir,
        state: StateDir,
        recipient: VaultRecipient,
        stamp: FileStamp,
        notes: Notes,
    ) -> Self {
        Self {
            vault_dir,
            state,
            recipient,
            stamp,
            notes,
        }
    }

    pub fn notes(&self) -> &Notes {
        &self.notes
    }

    /// Lock (decision 0048): ends the session
    /// and keeps only the vault and state directory handles, which are
    /// not secret, to unlock again. The notes, their indexes and the
    /// recipient are dropped here, and each wipes itself.
    pub fn into_dirs(self) -> (VaultDir, StateDir) {
        let Self {
            vault_dir, state, ..
        } = self;
        (vault_dir, state)
    }

    /// Applies `change` and saves the vault. On `Err`, unless
    /// `is_saved()`, nothing changed on disk or in memory.
    pub fn save(&mut self, change: Change) -> Result<(), SaveError> {
        let generation = self
            .notes
            .contents
            .generation
            .checked_add(1)
            .ok_or(SaveError::GenerationExhausted)?;
        let undo = self.apply(change, now())?;
        let old_generation = std::mem::replace(&mut self.notes.contents.generation, generation);
        if let Err(e) = self.write() {
            if !e.is_saved() {
                self.notes.contents.generation = old_generation;
                self.revert(undo);
                return Err(e);
            }
            self.after_commit();
            return Err(e);
        }
        // Saved: the old text in `undo` is dropped, which wipes it.
        drop(undo);
        self.after_commit();
        let counter = Counter::Vault(self.notes.contents.vault_id);
        generation::record_save(self.state.fd(), counter, generation).map_err(SaveError::Counter)
    }

    /// Seals, checks the stamp, then writes `VERSION` if needed and
    /// `vault.age`. Errors from `DirFsync` on `vault.age` come after the
    /// commit (`NotDurable`).
    fn write(&mut self) -> Result<(), SaveError> {
        let sealed =
            format::seal(&self.notes.contents, &self.recipient).map_err(SaveError::Seal)?;
        // As late as it can be without writing anything: the window for a
        // synced file to land unseen is the two writes below, not the seal.
        let current = stamp(self.vault_dir.fd(), VAULT_FILE).map_err(SaveError::Stamp)?;
        if current != Some(self.stamp) {
            return Err(SaveError::Changed);
        }
        if self.vault_dir.version() < FORMAT {
            format::write_version(self.vault_dir.fd()).map_err(SaveError::Version)?;
            self.vault_dir.set_version(FORMAT);
        }
        let fd = self.vault_dir.fd();
        // A fixed, valid name: FileName::new cannot refuse it.
        let name = FileName::new(VAULT_FILE).ok_or(SaveError::Write(WriteError {
            step: Step::Open,
            errno: Errno::INVAL,
        }))?;
        let (written, new) = atomic_write_stamped(fd, &name, Payload::Ciphertext(&sealed));
        // Committed: from now on the stamp is the file this session wrote,
        // taken from its own descriptor (review SR2).
        if let Some(new) = new {
            self.stamp = new;
        }
        written.map_err(|e| match e.step {
            Step::DirFsync => SaveError::NotDurable(e),
            _ => SaveError::Write(e),
        })
    }

    /// After `vault.age` was replaced: rebuild the indexes. The new file's
    /// stamp was taken in `write`, from the file it wrote; if it could not
    /// be, the stamp is left stale, so the next save is refused rather than
    /// risk overwriting.
    fn after_commit(&mut self) {
        self.notes.reindex();
    }

    fn apply(&mut self, change: Change, now: u64) -> Result<Undo, SaveError> {
        // Worked out on the notes as they are, before anything changes.
        let relinked = match &change {
            Change::Rename {
                note,
                folder,
                title,
            } if *note < self.notes.len() => {
                self.notes.relinked(*note, folder.as_str(), title.as_str())
            }
            // The new note's index once pushed: no link leads there yet.
            Change::New { folder, title, .. } => {
                self.notes
                    .relinked(self.notes.len(), folder.as_str(), title.as_str())
            }
            _ => Vec::new(),
        };
        let notes = &mut self.notes.contents.notes;
        match change {
            Change::Body { note, mut text } => {
                let target = notes.get_mut(note).ok_or(SaveError::NoSuchNote)?;
                std::mem::swap(&mut target.body, &mut text);
                let modified = std::mem::replace(&mut target.modified, now);
                Ok(Undo::Body {
                    note,
                    text,
                    modified,
                })
            }
            Change::New {
                folder,
                title,
                body,
            } => {
                // Before any rewrite, so a failure here changes nothing.
                let id = NoteId::random().map_err(SaveError::Random)?;
                let bodies = rewrite(notes, relinked, now);
                notes.push(Note {
                    id,
                    folder,
                    title,
                    created: now,
                    modified: now,
                    body,
                });
                Ok(Undo::New { bodies })
            }
            Change::Rename {
                note,
                mut folder,
                mut title,
            } => {
                let target = notes.get_mut(note).ok_or(SaveError::NoSuchNote)?;
                std::mem::swap(&mut target.folder, &mut folder);
                std::mem::swap(&mut target.title, &mut title);
                let modified = std::mem::replace(&mut target.modified, now);
                let bodies = rewrite(notes, relinked, now);
                Ok(Undo::Rename {
                    note,
                    folder,
                    title,
                    modified,
                    bodies,
                })
            }
            Change::Remove { note } => {
                if note >= notes.len() {
                    return Err(SaveError::NoSuchNote);
                }
                Ok(Undo::Remove {
                    note,
                    removed: notes.remove(note),
                })
            }
        }
    }

    fn revert(&mut self, undo: Undo) {
        let notes = &mut self.notes.contents.notes;
        match undo {
            Undo::Body {
                note,
                mut text,
                modified,
            } => {
                if let Some(target) = notes.get_mut(note) {
                    std::mem::swap(&mut target.body, &mut text);
                    target.modified = modified;
                }
            }
            Undo::New { bodies } => {
                notes.pop();
                restore(notes, bodies);
            }
            Undo::Rename {
                note,
                mut folder,
                mut title,
                modified,
                bodies,
            } => {
                restore(notes, bodies);
                if let Some(target) = notes.get_mut(note) {
                    std::mem::swap(&mut target.folder, &mut folder);
                    std::mem::swap(&mut target.title, &mut title);
                    target.modified = modified;
                }
            }
            Undo::Remove { note, removed } => notes.insert(note, removed),
        }
    }
}

/// Puts `relinked`'s new texts into their notes; returns the old texts
/// and times, for `restore`. `relinked` only names notes that exist.
fn rewrite(notes: &mut [Note], relinked: Vec<(usize, Zeroizing<String>)>, now: u64) -> Bodies {
    let mut bodies = Vec::with_capacity(relinked.len());
    for (index, text) in relinked {
        if let Some(other) = notes.get_mut(index) {
            let mut text = NoteText::from_zeroizing(text);
            std::mem::swap(&mut other.body, &mut text);
            let modified = std::mem::replace(&mut other.modified, now);
            bodies.push((index, text, modified));
        }
    }
    bodies
}

/// Undoes `rewrite`.
fn restore(notes: &mut [Note], bodies: Bodies) {
    for (index, mut text, modified) in bodies {
        if let Some(other) = notes.get_mut(index) {
            std::mem::swap(&mut other.body, &mut text);
            other.modified = modified;
        }
    }
}

/// Seconds since the Unix epoch (`clock_gettime`); 0 if the clock is set
/// before 1970.
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests;
