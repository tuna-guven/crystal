//! New block ids (decision 0075; its own file since step RF7): a block
//! chosen in the list that has no `^id` gets one, written at the block's
//! end, and the link is written with it.
//!
//! An id is `ID_LEN` characters drawn from the system's randomness by
//! rejection sampling (`new_id`), so every character is equally likely,
//! and never one the note already has. In the edited text the id and the
//! link go in as one undo step (`link_new_id`); in another note the
//! editor writes nothing there itself: it asks the session
//! (`BlockRequest`), which saves that note, then writes the link
//! (`Editor::link_block`). Every refusal changes nothing and says so: no
//! id could be drawn, `add_id` refused (the note would parse otherwise),
//! or the note is full. Requests hold positions and the id, never note
//! text.

use std::ops::Range;

use rustix::io::Errno;

use super::query::{Part, target};
use crate::md::blocks::{Block, add_id};
use crate::md::render::block_id;
use crate::notes::index::Notes;
use crate::screens::editor::Editor;
use crate::screens::editor::buffer::EditError;
use crate::storage::vault::codec::MAX_BODY_BYTES;

/// No id could be drawn: the random source failed, or 8 were taken.
const NO_NEW_ID: &str = "No new ^id could be made; nothing was changed.";

/// `add_id` refused: the id would change how the note parses.
pub const ID_REFUSED: &str = "An ^id there would change the note's Markdown; nothing was changed.";

/// The id and the link do not fit in a note.
pub const ID_FULL: &str = "The note is at its size limit (8 MiB); nothing was changed.";

/// A new id for a block of another note, asked of the session
/// (`EditorAction::LinkBlock`, decision 0075): it saves the id into that
/// note, then calls `Editor::link_block`. Positions and the random id
/// only, no note text.
pub struct BlockRequest {
    pub note: usize,
    /// The block's text, a range of that note's saved body.
    pub block: Range<usize>,
    id: [u8; ID_LEN],
    /// The text after `#^` in the edited text's link.
    typed: Range<usize>,
}

impl BlockRequest {
    /// The new id: ASCII from `ID_ALPHABET`, so never empty in practice;
    /// `add_id` refuses an empty one.
    pub fn id(&self) -> &str {
        std::str::from_utf8(&self.id).unwrap_or("")
    }
}

/// The characters of a new block id (decision 0075).
const ID_ALPHABET: &[u8; 36] = b"abcdefghijklmnopqrstuvwxyz0123456789";

/// Its length, and how many taken ids are drawn before giving up.
pub const ID_LEN: usize = 6;

const ID_TRIES: usize = 8;

/// Random bytes at and above this are dropped, so each of the 36
/// characters is equally likely (252 = 7 × 36).
const ID_BYTE_LIMIT: u8 = 252;

/// Refills of the random buffer for one id before giving up: a source
/// that only gave dropped bytes would loop forever.
const ID_REFILLS: usize = 64;

/// Where new ids' randomness comes from: `crypto::fill_random`
/// (`getrandom`), replaced in tests.
pub type Random = fn(&mut [u8]) -> Result<(), Errno>;

/// A new block id: `ID_LEN` characters from `ID_ALPHABET`, drawn from
/// `random` by rejection sampling, and not `taken`. None after `ID_TRIES`
/// taken ids, when `random` fails, or after `ID_REFILLS` refills.
pub fn new_id(random: Random, taken: impl Fn(&str) -> bool) -> Option<[u8; ID_LEN]> {
    for _ in 0..ID_TRIES {
        let mut id = [0u8; ID_LEN];
        let mut filled = 0;
        for _ in 0..ID_REFILLS {
            if filled == ID_LEN {
                break;
            }
            let mut bytes = [0u8; 16];
            random(&mut bytes).ok()?;
            for byte in bytes.into_iter().filter(|&b| b < ID_BYTE_LIMIT) {
                if filled < ID_LEN {
                    id[filled] = ID_ALPHABET[usize::from(byte % 36)];
                    filled += 1;
                }
            }
        }
        if filled < ID_LEN {
            return None;
        }
        if !taken(std::str::from_utf8(&id).ok()?) {
            return Some(id);
        }
    }
    None
}

impl Editor {
    /// A block of the edited text without an id was chosen: a new id goes
    /// at the block's end and into the link typed at `typed`, in one undo
    /// step, the later position first. Nothing changes, with a notice,
    /// when no id can be made, when `add_id` refuses it (the note would
    /// parse otherwise), or when it does not fit.
    pub(super) fn link_new_id(&mut self, block: &Block, typed: Range<usize>) {
        let text = self.text();
        // Taken: any id the note index would find in the text.
        let taken = |id: &str| {
            text.lines()
                .any(|line| block_id(line).is_some_and(|(_, found)| found == id))
        };
        let Some(raw) = new_id(self.random, taken) else {
            self.notice = Some(NO_NEW_ID);
            return;
        };
        // ` ^` and the id: ASCII, so a char boundary everywhere.
        let mut suffix = [0u8; ID_LEN + 2];
        suffix[..2].copy_from_slice(b" ^");
        suffix[2..].copy_from_slice(&raw);
        let (Ok(id), Ok(suffix)) = (std::str::from_utf8(&raw), std::str::from_utf8(&suffix)) else {
            return;
        };
        // Room first: it is cheaper than the parses `add_id` makes.
        let close = !text
            .get(typed.end..)
            .is_some_and(|rest| rest.starts_with("]]"));
        let added = suffix.len() + id.len() + if close { 2 } else { 0 };
        if text.len() + added > MAX_BODY_BYTES + typed.len() {
            self.notice = Some(ID_FULL);
            return;
        }
        let (Some(end), Some(_)) = (block.end(), add_id(text, block, id)) else {
            self.notice = Some(ID_REFUSED);
            return;
        };
        self.buffer.commit();
        // The block ends after the link (the paragraph typed in) or
        // before it; the later edit goes first, so the earlier position
        // still holds.
        let after_link = typed.start + id.len() + 2;
        let edited = if end >= typed.end {
            self.buffer
                .replace(end..end, suffix)
                .and_then(|()| self.link_text_at(typed, id, close))
                .map(|()| after_link)
        } else {
            self.link_text_at(typed, id, close)
                .and_then(|()| self.buffer.replace(end..end, suffix))
                .map(|()| after_link + suffix.len())
        };
        self.buffer.commit();
        match edited {
            Ok(cursor) => {
                self.dirty = true;
                self.collapse(cursor);
            }
            // Positions come from the parse and the query, so this does
            // not happen; if it did, the half-made step is undone.
            Err(_) => {
                self.buffer.undo();
                self.notice = Some(ID_REFUSED);
            }
        }
    }

    /// A block of another note without an id was chosen: a new id, not
    /// taken in that note, is kept for the session as a `BlockRequest`.
    /// Nothing is kept, with a notice, when the block takes no id, none
    /// can be made, or the note or the link would not fit.
    pub(super) fn request_new_id(
        &mut self,
        note: usize,
        block: &Block,
        typed: Range<usize>,
        notes: &Notes,
    ) {
        if note >= notes.len() {
            return;
        }
        if block.end().is_none() {
            self.notice = Some(ID_REFUSED);
            return;
        }
        let body = notes.note(note).body.as_str();
        let taken = |id: &str| {
            body.lines()
                .any(|line| block_id(line).is_some_and(|(_, found)| found == id))
        };
        let Some(id) = new_id(self.random, taken) else {
            self.notice = Some(NO_NEW_ID);
            return;
        };
        let text = self.text();
        let close = !text
            .get(typed.end..)
            .is_some_and(|rest| rest.starts_with("]]"));
        let link_added = ID_LEN + if close { 2 } else { 0 };
        if body.len() + ID_LEN + 2 > MAX_BODY_BYTES
            || text.len() + link_added > MAX_BODY_BYTES + typed.len()
        {
            self.notice = Some(ID_FULL);
            return;
        }
        self.block_request = Some(BlockRequest {
            note,
            block: block.text.clone(),
            id,
            typed,
        });
    }

    /// After the session saved `request`'s id into its note: the link is
    /// written with it, in one undo step, the cursor after its `]]`.
    /// False, nothing written, when the cursor is no longer in that link
    /// as it was.
    pub fn link_block(&mut self, request: &BlockRequest) -> bool {
        let typed = request.typed.clone();
        let same = target(self.text(), self.cursor)
            .and_then(|q| q.fragment)
            .is_some_and(|fragment| fragment == (Part::Block, typed.clone()));
        let id = request.id();
        if !same || id.is_empty() {
            return false;
        }
        let close = !self
            .text()
            .get(typed.end..)
            .is_some_and(|rest| rest.starts_with("]]"));
        self.buffer.commit();
        let written = self.link_text_at(typed.clone(), id, close);
        self.buffer.commit();
        match written {
            Ok(()) => {
                self.dirty = true;
                self.collapse(typed.start + id.len() + 2);
                true
            }
            // The buffer refused (the size limit): a half-written link
            // is undone.
            Err(_) => {
                self.buffer.undo();
                false
            }
        }
    }

    /// `typed` becomes `id`, with `]]` after it when `close`.
    fn link_text_at(
        &mut self,
        typed: Range<usize>,
        id: &str,
        close: bool,
    ) -> Result<(), EditError> {
        let at = typed.start + id.len();
        self.buffer.replace(typed, id)?;
        if close {
            self.buffer.replace(at..at, "]]")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
