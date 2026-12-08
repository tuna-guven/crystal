//! The unlocked vault in memory, terminal-free:
//!
//! - `model`: notes, folders and titles as `NoteText` (zeroizing; no Debug,
//!   Display, Serialize or Clone), the name rules, line counting;
//! - `index`: the names, tags and links built from the notes at unlock,
//!   never stored (decision 0034), and rewriting links on a rename;
//! - `session`: the open vault and the one function that saves it
//!   (refused when `vault.age` changed on disk; never merged);
//! - `search`: what `search` finds, as note numbers and byte ranges, never
//!   copies of note text;
//! - `settings`: the settings, in memory only (decision 0078).
//!
//! The decrypted vault comes from `storage::vault::codec`, which checked
//! every limit and name rule; note text itself stays untrusted and
//! reaches the screen only through `md` and `ui`.

pub mod index;
pub mod model;
pub mod search;
pub mod session;
pub mod settings;
