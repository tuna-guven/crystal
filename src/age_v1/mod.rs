//! Crystal's own implementation of the age v1 file format
//! (https://github.com/C2SP/C2SP/blob/main/age.md), byte-compatible with
//! age and rage, trimmed to what Crystal needs: scrypt and X25519
//! recipients, whole buffers of at most 32 MiB. No armor, plugins, SSH
//! keys or streaming I/O.
//!
//! Files that port age's code (age 0.12.1, age-core 0.12.0) name their
//! source file in a header; that code is used under the MIT license
//! (LICENSES/age-MIT.txt). Nothing here is a custom construction: every
//! step follows the spec and age's code.
//!
//! Since step C2, `crypto` encrypts and decrypts through this module.
//! Since step C3 the `age` crate is gone; the C2SP/CCTV vectors (`cctv`)
//! and files the age crate wrote before then (`rage`,
//! tests/corpus/age-rage/; decision 0043) check it.
//!
//! `encrypt` and `decrypt` follow age 0.12.1, src/protocol.rs
//! (`Encryptor::with_recipients`, `Decryptor`) and src/keys.rs, over
//! whole buffers. A file is the header, a 16-byte random payload nonce,
//! then the STREAM payload. Decryption parses the header, checks that a
//! scrypt stanza stands alone, reads the nonce, finds the file key by
//! trying each stanza in order, verifies the header MAC, and only then
//! touches the payload.

// Parsers of untrusted bytes must not panic (decision 0088): every index
// is checked (`get`) or carries an `expect` saying why it is in bounds.
#![cfg_attr(
    not(test),
    deny(
        clippy::indexing_slicing,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::cast_possible_truncation
    )
)]

use std::fmt;

use zeroize::Zeroizing;

use crate::model::assert_not_impl;

mod base64;
mod bech32;
#[cfg(test)]
mod cctv;
#[cfg(test)]
mod go_age;
mod header;
mod primitives;
#[cfg(test)]
pub(crate) mod rage;
mod scrypt;
mod stream;
pub(crate) mod x25519;

/// The length of an age file key (C2SP age: 128 bits).
const FILE_KEY_BYTES: usize = 16;

/// Why an age operation failed. Fixed variants only: no key, passphrase,
/// file or note bytes ever reach an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Error {
    /// Not a valid age v1 file: a malformed header or stanza (age's
    /// `InvalidHeader`).
    InvalidHeader,
    /// The scrypt stanza did not open: a wrong passphrase, or a damaged
    /// stanza; the two look the same (age's `DecryptionFailed`).
    DecryptionFailed,
    /// The scrypt stanza asks for a work factor above the allowed maximum
    /// (age's `ExcessiveWork`); refused before any scrypt work.
    ExcessiveWork,
    /// The kernel's random generator failed, or produced an all-zero
    /// X25519 share (age panics there; Crystal returns an error).
    Random,
    /// The header MAC does not match: the header was changed, or the file
    /// key is wrong (age's `InvalidMac`).
    InvalidMac,
    /// The payload after the nonce is missing, truncated, extended or
    /// damaged (age reports these as stream I/O errors).
    InvalidPayload,
    /// No stanza opens with this identity (age's `NoMatchingKeys`).
    NoMatch,
    /// `encrypt` was given no X25519 recipients (age's
    /// `MissingRecipients`).
    NoRecipients,
    /// More recipients than a header Crystal reads may hold
    /// (`header::MAX_STANZAS`).
    TooManyRecipients,
    /// Over `crypto::MAX_PLAINTEXT` or `crypto::MAX_CIPHERTEXT`, checked
    /// before any work or allocation.
    TooLarge,
}

/// Who a file is encrypted to.
pub(crate) enum Recipients<'a> {
    /// A passphrase at scrypt work factor `log_n`: the file's only stanza,
    /// as age requires.
    Passphrase { passphrase: &'a [u8], log_n: u8 },
    /// One or more X25519 public keys.
    X25519(&'a [x25519::Recipient]),
}

/// What a file is decrypted with.
pub(crate) enum Identity<'a> {
    /// A passphrase; a scrypt stanza asking for more than `max_log_n` is
    /// refused before any scrypt work.
    Passphrase { passphrase: &'a [u8], max_log_n: u8 },
    /// An X25519 secret key.
    X25519(&'a x25519::Identity),
}

/// Encrypts `plaintext` to `recipients`: a fresh file key wrapped once per
/// recipient, the header with its MAC, a fresh payload nonce, then the
/// STREAM payload (age's `Encryptor::with_recipients` and `wrap_output`).
pub(crate) fn encrypt(recipients: &Recipients<'_>, plaintext: &[u8]) -> Result<Vec<u8>, Error> {
    if plaintext.len() > crate::crypto::MAX_PLAINTEXT {
        return Err(Error::TooLarge);
    }
    let file_key = FileKey::generate()?;
    let stanzas = match recipients {
        Recipients::Passphrase { passphrase, log_n } => {
            vec![scrypt::wrap(&file_key, passphrase, *log_n)?]
        }
        Recipients::X25519([]) => return Err(Error::NoRecipients),
        Recipients::X25519(keys) if keys.len() > header::MAX_STANZAS => {
            return Err(Error::TooManyRecipients);
        }
        Recipients::X25519(keys) => keys
            .iter()
            .map(|key| key.wrap(&file_key))
            .collect::<Result<_, _>>()?,
    };
    // Cannot fail: at most MAX_STANZAS stanzas of a few dozen bytes each.
    let header = header::write(&stanzas, file_key.expose()).ok_or(Error::TooManyRecipients)?;
    let mut nonce = [0; stream::PAYLOAD_NONCE_LEN];
    crate::crypto::fill_random(&mut nonce).map_err(|_| Error::Random)?;
    let payload_key = stream::payload_key(file_key.expose(), &nonce);
    let payload = stream::encrypt(&payload_key, plaintext).ok_or(Error::TooLarge)?;

    let mut file = Vec::with_capacity(header.len() + nonce.len() + payload.len());
    file.extend_from_slice(&header);
    file.extend_from_slice(&nonce);
    file.extend_from_slice(&payload);
    Ok(file)
}

/// Decrypts an age file with `identity` (age's `Decryptor::new_buffered`
/// and `decrypt`). The plaintext is returned in a wiped buffer; nothing of
/// it is returned unless every chunk authenticated.
pub(crate) fn decrypt(identity: &Identity<'_>, file: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    if file.len() > crate::crypto::MAX_CIPHERTEXT {
        return Err(Error::TooLarge);
    }
    let (header, rest) = header::parse(file).ok_or(Error::InvalidHeader)?;
    // age's `HeaderV1::is_valid`: a scrypt stanza must be the only one.
    let any_scrypt = header
        .stanzas
        .iter()
        .any(|s| s.tag == scrypt::SCRYPT_RECIPIENT_TAG);
    if any_scrypt && header.stanzas.len() != 1 {
        return Err(Error::InvalidHeader);
    }
    // The nonce is read before any stanza is tried, as age does, so a
    // truncated file costs no scrypt work. A missing or short nonce is a
    // header failure (CCTV `stream_no_nonce`, `stream_short_nonce`).
    let (nonce, payload) = rest
        .split_first_chunk::<{ stream::PAYLOAD_NONCE_LEN }>()
        .ok_or(Error::InvalidHeader)?;

    // The first stanza this identity answers for decides, as age's
    // `find_map` over the stanzas.
    let file_key = header
        .stanzas
        .iter()
        .find_map(|stanza| match identity {
            Identity::Passphrase {
                passphrase,
                max_log_n,
            } => scrypt::unwrap(stanza, passphrase, *max_log_n),
            Identity::X25519(key) => key.unwrap(stanza),
        })
        .unwrap_or(Err(Error::NoMatch))?;

    if !header.verify_mac(file_key.expose()) {
        return Err(Error::InvalidMac);
    }
    let payload_key = stream::payload_key(file_key.expose(), nonce);
    stream::decrypt(&payload_key, payload).ok_or(Error::InvalidPayload)
}

#[cfg(test)]
mod tests;

/// An age file key: 16 bytes on the heap (as age's `SecretBox`), filled in
/// place and wiped on drop, so moving a `FileKey` copies only a pointer.
/// No Debug, Display or Clone, so it cannot be printed or copied by
/// accident.
pub(super) struct FileKey(Box<Zeroizing<[u8; FILE_KEY_BYTES]>>);

assert_not_impl!(FileKey: fmt::Debug, fmt::Display, Clone);

impl FileKey {
    fn zeroed() -> Self {
        Self(Box::new(Zeroizing::new([0; FILE_KEY_BYTES])))
    }

    /// A new random file key from the kernel (getrandom, no file access).
    pub(super) fn generate() -> Result<Self, Error> {
        let mut key = Self::zeroed();
        crate::crypto::fill_random(&mut **key.0).map_err(|_| Error::Random)?;
        Ok(key)
    }

    /// The key from an unwrapped stanza body. None unless exactly 16 bytes.
    fn from_slice(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != FILE_KEY_BYTES {
            return None;
        }
        let mut key = Self::zeroed();
        key.0.copy_from_slice(bytes);
        Some(key)
    }

    pub(super) fn expose(&self) -> &[u8; FILE_KEY_BYTES] {
        &self.0
    }
}
