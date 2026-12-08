//! The crypto boundary and the disk: plaintext above `crypto`, ciphertext
//! below it.
//!
//! - `crypto`: the only module that calls the `age` crate (decision 0093):
//!   the vault identity, encrypting and decrypting the vault, Crystal's
//!   scrypt policy and size limits, generated passphrases;
//! - `vault`: the vault directory, the file formats, Padmé padding, the
//!   generation counter and pin, and the atomic writer, the only way
//!   Crystal writes a file (ciphertext, or the fixed public `VERSION`,
//!   `*.gen` and `*.pin` formats); `vault::codec` turns notes into the
//!   plaintext bytes `crypto` encrypts, in zeroizing buffers.
//!
//! Trusts nothing read from disk: every file is checked for size and form
//! before it is parsed, and every error carries fixed text and errnos
//! only.

pub mod crypto;
pub mod vault;
