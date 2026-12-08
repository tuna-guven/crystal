//! Vault contents to bytes and back (docs/design/storage.md, "Vault
//! contents"; decision 0034), with postcard.
//!
//! Format 2, written (postcard: integers are varints, strings and lists
//! carry a varint length):
//!
//! ```text
//! format: u16 = 2 | vault_id: [u8; 32] | generation: u64 | notes: [Note]
//! Note = id: [u8; 16] | folder: str | title: str | created: u64
//!        | modified: u64 | body: str
//! ```
//!
//! Format 1, still read: no `folder`, and `tags: [str]` after `title`.
//! Its notes get an empty folder, and their tags are appended to the body
//! as Obsidian `#tag` text; the next save writes format 2.
//!
//! The format number is decoded on its own first, so an unknown version is
//! refused before anything else is parsed. Field order is the on-disk
//! order; changing it, or a limit below, needs a new format number.
//!
//! `NoteText` has no `Serialize`, so the notes go through wire structs
//! that only borrow `&str`. Encoding writes into one zeroizing buffer of
//! the exact final size, so it never grows and leaves no partial copies
//! behind. Decoding borrows `&str` straight from the decrypted buffer,
//! checks every limit and name rule, and only then copies each string
//! once, into its own `Zeroizing<String>`.

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "sealed and opened by `crystal init` and unlock (#14, #15)"
    )
)]

use std::collections::HashSet;
use std::fmt;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::notes::model::name::{self, NameError};
use crate::notes::model::{Note, NoteId, NoteText, VaultId, assert_not_impl};

/// The vault format this build writes, and the newest it reads.
pub const FORMAT: u16 = 2;
/// The oldest format this build reads.
pub const OLDEST_FORMAT: u16 = 1;

/// Limits, checked when decoding and when encoding, so Crystal never
/// writes a vault it would refuse to read. The whole encoded vault must
/// also fit `crypto::MAX_PLAINTEXT` once padded. Titles and folders are
/// limited by the name rules (`model::name`).
pub const MAX_NOTES: usize = 100_000;
pub const MAX_BODY_BYTES: usize = 8 << 20;

/// Format 1's own limits, for reading it.
const V1_MAX_TITLE_BYTES: usize = 1024;
const V1_MAX_TAGS_PER_NOTE: usize = 64;
const V1_MAX_TAG_BYTES: usize = 256;

/// Everything in vault.age. No Debug, Clone or Serialize: it holds notes.
pub struct VaultContents {
    pub vault_id: VaultId,
    /// +1 on every save; compared with the state directory's counter to
    /// detect rollback.
    pub generation: u64,
    pub notes: Vec<Note>,
}

assert_not_impl!(VaultContents: fmt::Debug, fmt::Display, serde::Serialize, Clone);

/// One format-2 note as postcard sees it: borrowed text, nothing owned.
#[derive(Serialize, Deserialize)]
struct WireNote<'a> {
    id: [u8; 16],
    #[serde(borrow)]
    folder: &'a str,
    #[serde(borrow)]
    title: &'a str,
    created: u64,
    modified: u64,
    #[serde(borrow)]
    body: &'a str,
}

/// One format-1 note, read only.
#[derive(Deserialize)]
struct WireNoteV1<'a> {
    id: [u8; 16],
    #[serde(borrow)]
    title: &'a str,
    #[serde(borrow)]
    tags: Vec<&'a str>,
    created: u64,
    modified: u64,
    #[serde(borrow)]
    body: &'a str,
}

/// Everything after the format number.
#[derive(Serialize, Deserialize)]
struct WireVault<N> {
    vault_id: [u8; 32],
    generation: u64,
    notes: Vec<N>,
}

// They point at note text, so they follow the same rule as NoteText.
assert_not_impl!(WireNote<'static>: fmt::Debug, fmt::Display, Clone);
assert_not_impl!(WireNoteV1<'static>: fmt::Debug, fmt::Display, Clone);
assert_not_impl!(WireVault<WireNote<'static>>: fmt::Debug, fmt::Display, Clone);

impl<'a> WireNote<'a> {
    fn borrow(note: &'a Note) -> Self {
        Self {
            id: *note.id.as_bytes(),
            folder: note.folder.as_str(),
            title: note.title.as_str(),
            created: note.created,
            modified: note.modified,
            body: note.body.as_str(),
        }
    }

    fn to_note(&self) -> Note {
        Note {
            id: NoteId::from_bytes(self.id),
            folder: text(self.folder),
            title: text(self.title),
            created: self.created,
            modified: self.modified,
            body: text(self.body),
        }
    }
}

impl WireNoteV1<'_> {
    /// Format 1's limits, before anything is copied.
    fn check(&self) -> Result<(), CodecError> {
        if self.title.len() > V1_MAX_TITLE_BYTES
            || self.body.len() > MAX_BODY_BYTES
            || self.tags.iter().any(|t| t.len() > V1_MAX_TAG_BYTES)
        {
            return Err(CodecError::FieldTooLong);
        }
        if self.tags.len() > V1_MAX_TAGS_PER_NOTE {
            return Err(CodecError::TooManyTags);
        }
        Ok(())
    }

    /// The note in format 2: top level, tags appended to the body as
    /// `#tag`, separated from it by an empty line.
    fn to_note(&self) -> Note {
        let tags_len: usize = self.tags.iter().map(|t| t.len() + 2).sum();
        let mut body = Zeroizing::new(String::with_capacity(self.body.len() + 2 + tags_len));
        body.push_str(self.body);
        if !self.tags.is_empty() {
            if !self.body.is_empty() {
                body.push_str("\n\n");
            }
            for (i, tag) in self.tags.iter().enumerate() {
                if i > 0 {
                    body.push(' ');
                }
                body.push('#');
                body.push_str(tag);
            }
        }
        Note {
            id: NoteId::from_bytes(self.id),
            folder: text(""),
            title: text(self.title),
            created: self.created,
            modified: self.modified,
            body: NoteText::from_zeroizing(body),
        }
    }
}

/// The format-2 rules over borrowed fields: note count, body size, name
/// rules, unique ids and unique names.
fn check<'a>(
    notes: impl ExactSizeIterator<Item = ([u8; 16], &'a str, &'a str, &'a str)>,
) -> Result<(), CodecError> {
    if notes.len() > MAX_NOTES {
        return Err(CodecError::TooManyNotes);
    }
    let mut ids = HashSet::with_capacity(notes.len());
    let mut names = HashSet::with_capacity(notes.len());
    for (id, folder, title, body) in notes {
        if body.len() > MAX_BODY_BYTES {
            return Err(CodecError::FieldTooLong);
        }
        name::check_folder(folder).map_err(CodecError::Name)?;
        name::check_segment(title).map_err(CodecError::Name)?;
        if !ids.insert(id) {
            return Err(CodecError::DuplicateId);
        }
        if !names.insert(name::unique_key(folder, title)) {
            return Err(CodecError::DuplicateName);
        }
    }
    Ok(())
}

fn check_notes(notes: &[Note]) -> Result<(), CodecError> {
    check(notes.iter().map(|n| {
        (
            *n.id.as_bytes(),
            n.folder.as_str(),
            n.title.as_str(),
            n.body.as_str(),
        )
    }))
}

/// One copy, into an allocation of exactly the right size.
fn text(s: &str) -> NoteText {
    NoteText::from_zeroizing(Zeroizing::new(s.to_owned()))
}

/// Fixed messages only: never a byte or a note from the input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodecError {
    /// postcard failed to encode, at the named stage (decision 0096).
    /// Plain structs cannot fail to encode; a refusal all the same.
    Encode(&'static str),
    /// The contents end in the middle of a field (postcard
    /// `DeserializeUnexpectedEnd`).
    CutShort,
    /// A text field is not UTF-8 (`DeserializeBadUtf8`).
    BadUtf8,
    /// A variable-length number does not end (`DeserializeBadVarint`).
    BadNumber,
    /// A field holds a value its type does not allow (`DeserializeBadBool`,
    /// `BadChar`, `BadOption`, `BadEnum`).
    BadValue,
    /// Anything else postcard reports (a serde length mismatch, a variant
    /// a later postcard adds).
    Malformed,
    TrailingBytes,
    UnknownFormat,
    TooManyNotes,
    TooManyTags,
    FieldTooLong,
    DuplicateId,
    Name(NameError),
    DuplicateName,
    /// The blob's format is newer than the vault's `VERSION` allows.
    NewerThanVersion,
}

impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Encode(stage) => write!(f, "encoding the vault failed while {stage}"),
            Self::CutShort => f.write_str("the vault contents end in the middle of a field"),
            Self::BadUtf8 => f.write_str("a text field in the vault contents is not valid UTF-8"),
            Self::BadNumber => f.write_str("a number in the vault contents is malformed"),
            Self::BadValue => {
                f.write_str("a field in the vault contents holds a value its type does not allow")
            }
            Self::Malformed => {
                f.write_str("the vault contents do not match the structure Crystal expects")
            }
            Self::TrailingBytes => f.write_str("vault contents have unexpected trailing bytes"),
            Self::UnknownFormat => {
                f.write_str("the vault uses a format this version of Crystal cannot read")
            }
            Self::TooManyNotes => f.write_str("the vault has more notes than Crystal allows"),
            Self::TooManyTags => f.write_str("a note has more tags than Crystal allows"),
            Self::FieldTooLong => {
                f.write_str("a note's title, tag or body is longer than Crystal allows")
            }
            Self::DuplicateId => f.write_str("two notes in the vault have the same id"),
            Self::Name(e) => e.fmt(f),
            Self::DuplicateName => f.write_str(
                "two notes in the vault have the same name (folder and title, ignoring case)",
            ),
            Self::NewerThanVersion => f.write_str(
                "the vault's contents are in a newer format than its VERSION file allows",
            ),
        }
    }
}

impl std::error::Error for CodecError {}

/// The vault as format-2 postcard bytes, in a zeroizing buffer of the
/// exact size. Refuses contents that break a limit or a name rule, or
/// repeat a note id or name.
pub fn encode(contents: &VaultContents) -> Result<Zeroizing<Vec<u8>>, CodecError> {
    check_notes(&contents.notes)?;
    let wire = WireVault {
        vault_id: *contents.vault_id.as_bytes(),
        generation: contents.generation,
        notes: contents
            .notes
            .iter()
            .map(WireNote::borrow)
            .collect::<Vec<_>>(),
    };
    let framed = (FORMAT, &wire);
    let size = postcard::serialize_with_flavor(&framed, postcard::ser_flavors::Size::default())
        .map_err(|_| CodecError::Encode("measuring its size"))?;
    let mut out = Zeroizing::new(vec![0; size]);
    let used = postcard::to_slice(&framed, &mut out)
        .map_err(|_| CodecError::Encode("writing it"))?
        .len();
    if used != size {
        return Err(CodecError::Encode("checking its size"));
    }
    Ok(out)
}

/// The vault back from postcard bytes, format 1 or 2. Fails closed: an
/// unknown format, malformed input (including invalid UTF-8 and a cut-off
/// encoding), a broken limit or name rule, a repeated note id or name, and
/// any byte left over are refused. Limits are checked before any note text
/// is copied.
pub fn decode(bytes: &[u8]) -> Result<VaultContents, CodecError> {
    decode_at_most(bytes, FORMAT)
}

/// As `decode`, refusing a format newer than `max`: the vault's `VERSION`
/// names the newest format its directory may hold.
pub fn decode_at_most(bytes: &[u8], max: u16) -> Result<VaultContents, CodecError> {
    let (format, rest): (u16, _) =
        postcard::take_from_bytes(bytes).map_err(|e| decode_failed(&e))?;
    if format > max && format <= FORMAT {
        return Err(CodecError::NewerThanVersion);
    }
    match format {
        FORMAT => {
            let wire = take_all::<WireNote<'_>>(rest)?;
            check(wire.notes.iter().map(|n| (n.id, n.folder, n.title, n.body)))?;
            Ok(VaultContents {
                vault_id: VaultId::from_bytes(wire.vault_id),
                generation: wire.generation,
                notes: wire.notes.iter().map(WireNote::to_note).collect(),
            })
        }
        OLDEST_FORMAT => {
            let wire = take_all::<WireNoteV1<'_>>(rest)?;
            if wire.notes.len() > MAX_NOTES {
                return Err(CodecError::TooManyNotes);
            }
            wire.notes.iter().try_for_each(WireNoteV1::check)?;
            let notes: Vec<Note> = wire.notes.iter().map(WireNoteV1::to_note).collect();
            // The converted notes must meet format 2's rules too.
            check_notes(&notes)?;
            Ok(VaultContents {
                vault_id: VaultId::from_bytes(wire.vault_id),
                generation: wire.generation,
                notes,
            })
        }
        _ => Err(CodecError::UnknownFormat),
    }
}

/// postcard's decoding error to Crystal's, by variant; its text is never
/// read (decision 0096). postcard marks the enum `non_exhaustive`.
fn decode_failed(e: &postcard::Error) -> CodecError {
    use postcard::Error as E;
    match e {
        E::DeserializeUnexpectedEnd => CodecError::CutShort,
        E::DeserializeBadUtf8 => CodecError::BadUtf8,
        E::DeserializeBadVarint => CodecError::BadNumber,
        E::DeserializeBadBool
        | E::DeserializeBadChar
        | E::DeserializeBadOption
        | E::DeserializeBadEnum => CodecError::BadValue,
        _ => CodecError::Malformed,
    }
}

/// The rest of the input as one `WireVault`, with nothing left over.
fn take_all<'a, N: Deserialize<'a>>(bytes: &'a [u8]) -> Result<WireVault<N>, CodecError> {
    let (wire, rest): (WireVault<N>, _) =
        postcard::take_from_bytes(bytes).map_err(|e| decode_failed(&e))?;
    if !rest.is_empty() {
        return Err(CodecError::TrailingBytes);
    }
    Ok(wire)
}

#[cfg(test)]
mod tests;
