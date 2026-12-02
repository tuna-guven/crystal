//! Crypto boundary: the age identity and encrypt/decrypt of the vault blob.
//! Plaintext above this module, ciphertext below.
//!
//! Everything goes through Crystal's own implementation of the age v1
//! format (`crate::age_v1`, decision 0042); the files are plain age files.
//! This module adds four things on top: Crystal's scrypt policy (decision
//! 0027), size limits checked before any allocation, error values that
//! carry no text from the input, and types that keep secrets from reaching
//! Debug, Display, Clone or serde.

// Code that handles untrusted bytes must not panic (decision 0088):
// every index is checked (`get`) or carries an `expect` saying why it is
// in bounds.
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

use rustix::io::Errno;
use rustix::rand::{GetRandomFlags, getrandom};
use zeroize::{Zeroize, Zeroizing};

use crate::age_v1::{self, x25519};

use crate::model::assert_not_impl;

/// Fills `buf` from the kernel's cryptographically secure generator (the
/// getrandom syscall, through rustix). No flags: it blocks until the pool
/// is seeded at boot instead of returning weak bytes, and never reads
/// /dev/urandom, so it needs no file access inside the sandbox. Retries on
/// EINTR and on short reads.
#[expect(
    clippy::indexing_slicing,
    reason = "filled < buf.len() by the loop condition"
)]
pub fn fill_random(buf: &mut [u8]) -> Result<(), Errno> {
    let mut filled = 0;
    while filled < buf.len() {
        match getrandom(&mut buf[filled..], GetRandomFlags::empty()) {
            Ok(n) => filled += n,
            Err(Errno::INTR) => {}
            Err(errno) => return Err(errno),
        }
    }
    Ok(())
}

/// Crockford's base32 alphabet: digits and capitals without I, L, O and
/// U, so nothing reads as another symbol (decision 0083).
const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Symbols in a generated passphrase: 20 of 5 bits, 100 bits in all.
pub const CODE_SYMBOLS: usize = 20;

/// Symbols between two hyphens.
const CODE_GROUP: usize = 4;

/// A code's length as shown: the symbols and a hyphen between groups.
const CODE_LEN: usize = CODE_SYMBOLS + CODE_SYMBOLS / CODE_GROUP - 1;

/// The largest plaintext Crystal encrypts: 32 MiB, far beyond any text
/// vault, and well inside the 2 GiB locked-memory minimum
/// (docs/design/startup.md, step 4) with the ciphertext and a decoded
/// copy alongside.
pub const MAX_PLAINTEXT: usize = 32 << 20;

/// The largest ciphertext Crystal decrypts: `MAX_PLAINTEXT`, plus age's 16
/// bytes per 64 KiB chunk, plus 64 KiB for the header (stanzas, MAC,
/// nonce). Checked before anything is parsed or allocated.
pub const MAX_CIPHERTEXT: usize = MAX_PLAINTEXT + MAX_PLAINTEXT / 4096 + (64 << 10);

/// age's scrypt work factor (log2 N) in test builds only, so the tests run
/// in milliseconds. Every other build uses `scrypt_policy`, and the release
/// binary has no way to lower it.
#[cfg(test)]
const TEST_SCRYPT_LOG_N: u8 = 10;

/// What `fitting_log_n` returns for an unlimited RLIMIT_MEMLOCK (2^30
/// needs 1 TiB); `policy_for` caps decryption far below it.
const MAX_SCRYPT_LOG_N: u8 = 30;

/// The largest log2 N Crystal ever decrypts, whatever the memlock limit:
/// 4 GiB and about 8 s on a fast machine, so a planted `identity.age`
/// cannot make an unlock run for minutes (decision 0027). Files written
/// by age's timed factor before 0027 stay within it.
const MAX_DECRYPT_LOG_N: u8 = 22;

/// scrypt work factors for this run (decision 0027).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ScryptPolicy {
    /// log2 N for new passphrase files.
    encrypt: u8,
    /// The largest log2 N accepted when decrypting; above it, a file is
    /// refused as WorkFactorTooHigh before any scrypt work.
    max_decrypt: u8,
}

/// The largest log2 N whose scrypt memory (128 * r * N bytes, r = 8 in
/// age, so 2^(log N + 10)) fits in half of the locked-memory limit
/// `memlock` (`None`: unlimited). Every allocation is locked (mlockall with
/// MCL_FUTURE), so scrypt beyond the limit would abort; the other half
/// stays free for the vault and everything else.
fn fitting_log_n(memlock: Option<u64>) -> u8 {
    let Some(limit) = memlock else {
        return MAX_SCRYPT_LOG_N;
    };
    let half = limit / 2;
    if half < 1 << 11 {
        return 1;
    }
    let log2 = 63 - half.leading_zeros();
    u8::try_from(log2 - 10)
        .unwrap_or(MAX_SCRYPT_LOG_N)
        .min(MAX_SCRYPT_LOG_N)
}

/// log2 N for every passphrase file Crystal writes, on every device: the
/// largest whose memory fits in half of `harden::MEMLOCK_FLOOR` (1 GiB),
/// so any device that starts Crystal can open it. Fixed, not timed:
/// `identity.age` is synced, and a factor picked by a faster or larger
/// machine could be refused elsewhere (decision 0027).
const ENCRYPT_LOG_N: u8 = 20;

/// The scrypt policy for a run with memlock hard limit `memlock`.
/// Decryption accepts up to log N 22 (files written at 18 before the
/// factor rose, and by age's timed factor before 0027, still open), and
/// never more than fits in half the limit, where scrypt would abort the
/// process.
fn policy_for(memlock: Option<u64>) -> ScryptPolicy {
    ScryptPolicy {
        encrypt: ENCRYPT_LOG_N,
        max_decrypt: MAX_DECRYPT_LOG_N.min(fitting_log_n(memlock)),
    }
}

/// This run's policy: `policy_for` the memlock hard limit, read once.
/// Test builds use log N 10 instead, so the unit tests run in
/// milliseconds; the binary has no way to lower the factor.
fn scrypt_policy() -> ScryptPolicy {
    #[cfg(test)]
    {
        ScryptPolicy {
            encrypt: TEST_SCRYPT_LOG_N,
            max_decrypt: TEST_SCRYPT_LOG_N + 4,
        }
    }
    #[cfg(not(test))]
    {
        static POLICY: std::sync::OnceLock<ScryptPolicy> = std::sync::OnceLock::new();
        *POLICY.get_or_init(|| {
            policy_for(rustix::process::getrlimit(rustix::process::Resource::Memlock).maximum)
        })
    }
}

/// Why encryption or decryption failed. Fixed variants only: file
/// contents and passphrases never reach a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CryptoError {
    /// The scrypt stanza did not open with this passphrase. A bit flip in
    /// that stanza looks exactly the same: age's format cannot tell them
    /// apart.
    WrongPassphrase,
    /// The file is not encrypted to this key: no stanza matches, or a
    /// passphrase was given for a key-encrypted file, or the other way round.
    NotForThisKey,
    /// Not a valid age file: bad or truncated header, wrong MAC, damaged
    /// or truncated payload, unknown version, or a scrypt stanza mixed
    /// with other stanzas.
    Corrupt,
    /// Over `MAX_PLAINTEXT` or `MAX_CIPHERTEXT`.
    TooLarge,
    /// The file asks for a scrypt work factor far above what this machine
    /// manages in a second (age refuses over 16 times its own target), so
    /// a planted file cannot make unlock run for hours.
    WorkFactorTooHigh,
    /// `encrypt_to_recipients` was given no recipients.
    NoRecipients,
    /// Encryption failed: more recipients than an age header Crystal reads
    /// may hold (cannot happen with Crystal's one vault recipient).
    EncryptFailed,
    /// The kernel's random generator failed while making a key, nonce or
    /// salt (age's `OsRng` panicked there).
    RandomFailed,
}

impl fmt::Display for CryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::WrongPassphrase => "wrong passphrase",
            Self::NotForThisKey => "the file is not encrypted to this key",
            Self::Corrupt => "the encrypted file is damaged or not an age file",
            Self::TooLarge => "the encrypted file is too large",
            Self::WorkFactorTooHigh => {
                "the passphrase file needs more scrypt work or memory than Crystal allows here \
                 (a higher RLIMIT_MEMLOCK allows more memory; see docs/guide/setup.md)"
            }
            Self::NoRecipients => "no recipients to encrypt to",
            Self::EncryptFailed => "encryption failed",
            Self::RandomFailed => "cannot get random bytes from the kernel",
        })
    }
}

impl std::error::Error for CryptoError {}

/// Bytes produced by age encryption (`crate::age_v1`). The field is private and the only
/// constructors live in this module, so code outside `crypto` cannot label
/// arbitrary bytes as ciphertext and hand them to `vault::atomic_write`.
pub struct Ciphertext(Vec<u8>);

impl Ciphertext {
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Tests in other modules need ciphertext without encrypting. Test
    /// builds only: the real program has no way in.
    #[cfg(test)]
    pub fn for_test(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }
}

/// A passphrase: non-empty UTF-8 (what age tools accept, so a passphrase
/// file can be opened with age or rage too), in a buffer wiped on drop.
/// Deliberately no Debug, Display, Clone or Serialize.
pub struct Passphrase(Zeroizing<Vec<u8>>);

assert_not_impl!(Passphrase: fmt::Debug, fmt::Display, serde::Serialize, Clone);

impl Passphrase {
    /// None for an empty or non-UTF-8 passphrase.
    pub fn new(bytes: Zeroizing<Vec<u8>>) -> Option<Self> {
        let valid = !bytes.is_empty() && std::str::from_utf8(&bytes).is_ok();
        valid.then_some(Self(bytes))
    }

    /// The bytes scrypt takes: the UTF-8 encoding, as age uses it. No copy.
    fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// A new passphrase (decision 0083): `CODE_SYMBOLS` Crockford base32
    /// symbols from the kernel's generator, 5 bits each (100 bits), shown
    /// and sealed in groups of four, `7KQM-3XHV-R9TD-2BWN-QF8A`. Each
    /// random byte gives one symbol through its low 5 bits: 32 is a power
    /// of two, so every symbol is equally likely. Both buffers are wiped.
    #[expect(
        clippy::indexing_slicing,
        reason = "a 5-bit index into the 32-symbol alphabet"
    )]
    pub fn generate() -> Result<Self, Errno> {
        let mut random = Zeroizing::new([0u8; CODE_SYMBOLS]);
        fill_random(&mut random[..])?;
        let mut code = Zeroizing::new(Vec::with_capacity(CODE_LEN));
        for (i, byte) in random.iter().enumerate() {
            if i > 0 && i % CODE_GROUP == 0 {
                code.push(b'-');
            }
            code.push(CROCKFORD[usize::from(byte & 31)]);
        }
        Ok(Self(code))
    }

    /// The code as shown, when this input is a code typed another way
    /// (decision 0083): lower case, spaces or hyphens anywhere, O for 0,
    /// I or L for 1. None when the input is no code, or is already as
    /// shown, so unlock tries it as typed. The output has its full
    /// capacity up front: no reallocation leaves a copy behind.
    pub fn normalized(&self) -> Option<Self> {
        let mut code = Zeroizing::new(Vec::with_capacity(CODE_LEN));
        let mut symbols = 0;
        for &byte in self.0.iter() {
            let symbol = match byte.to_ascii_uppercase() {
                b' ' | b'-' => continue,
                b'O' => b'0',
                b'I' | b'L' => b'1',
                other if CROCKFORD.contains(&other) => other,
                _ => return None,
            };
            if symbols == CODE_SYMBOLS {
                return None;
            }
            if symbols > 0 && symbols % CODE_GROUP == 0 {
                code.push(b'-');
            }
            code.push(symbol);
            symbols += 1;
        }
        (symbols == CODE_SYMBOLS && *code != *self.0).then_some(Self(code))
    }

    /// The bytes to show, only for a code in its shown form (symbols and
    /// hyphens in their places): a typed passphrase can never reach the
    /// screen through this, and nothing shown can be a terminal control.
    pub fn shown_code(&self) -> Option<&[u8]> {
        let shown = self.0.len() == CODE_LEN
            && self.0.iter().enumerate().all(|(i, b)| {
                if i % (CODE_GROUP + 1) == CODE_GROUP {
                    *b == b'-'
                } else {
                    CROCKFORD.contains(b)
                }
            });
        shown.then_some(&self.0[..])
    }

    /// Debug and test builds only: the length in bytes, for the prompt
    /// tests (the `len=<n>` line and the unit tests). Never the content.
    #[cfg(any(test, debug_assertions))]
    pub fn len_for_test(&self) -> usize {
        self.0.len()
    }
}

/// The vault's X25519 identity. Only ever on the heap; the key type
/// (x25519-dalek's `StaticSecret`, `zeroize` feature on) wipes itself when
/// dropped. It is never serialized except into an age encryption call
/// here, and has no Debug, Display, Clone or Serialize.
///
/// Not a `secrecy::SecretBox` as #8 first proposed (decision 0013): the
/// identity wipes itself on drop, which is what `SecretBox` would add.
pub struct VaultIdentity(Box<x25519::Identity>);

assert_not_impl!(VaultIdentity: fmt::Debug, fmt::Display, serde::Serialize, Clone);

/// The vault's recipient (public key), kept for the session so each save
/// can seal `vault.age` after the identity is wiped. Private data
/// (decision 0044): no Debug, Display,
/// Clone or Serialize, so it cannot reach a message, a log or a file. The
/// key never leaves this type: the only thing it does is encrypt. Wiped on
/// drop (best effort, like every wiped value: a move may leave a copy).
pub struct VaultRecipient(Box<x25519::Recipient>);

assert_not_impl!(VaultRecipient: fmt::Debug, fmt::Display, serde::Serialize, Clone);

impl VaultRecipient {
    /// Encrypts `secret` to the vault's recipient, for `vault.age`.
    pub fn encrypt(&self, secret: &[u8]) -> Result<Ciphertext, CryptoError> {
        encrypt_to_recipients(secret, std::slice::from_ref(&self.0))
    }

    /// Encrypts `secret` to this recipient and `next`: the `vault.age`
    /// that `crystal passwd` writes while it moves the vault to a new
    /// identity, which opens with either (decision 0065). The copies of
    /// both recipients are wiped before returning.
    pub fn encrypt_with(
        &self,
        next: &VaultRecipient,
        secret: &[u8],
    ) -> Result<Ciphertext, CryptoError> {
        let mut both = [(*self.0).clone(), (*next.0).clone()];
        let sealed = encrypt_to_recipients(secret, &both);
        both.iter_mut().for_each(Zeroize::zeroize);
        sealed
    }
}

impl Drop for VaultRecipient {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl VaultIdentity {
    /// A new random identity, from the kernel's generator (getrandom).
    pub fn generate() -> Result<Self, CryptoError> {
        x25519::Identity::generate()
            .map(|identity| Self(Box::new(identity)))
            .map_err(|_| CryptoError::RandomFailed)
    }

    /// The public key `vault.age` is encrypted to; the tests compare it.
    /// Crystal itself keeps only `vault_recipient` (decision 0044).
    #[cfg(test)]
    pub fn recipient(&self) -> x25519::Recipient {
        self.0.to_public()
    }

    /// The recipient to keep for saving once the identity is wiped.
    pub fn vault_recipient(&self) -> VaultRecipient {
        VaultRecipient(Box::new(self.0.to_public()))
    }

    /// `identity.age` (sealed with the passphrase) and `identity.backup.age`
    /// (sealed with the recovery code): the identity's age string
    /// (`AGE-SECRET-KEY-1…`), encrypted to the passphrase alone.
    pub fn seal_with_passphrase(&self, pass: &Passphrase) -> Result<Ciphertext, CryptoError> {
        let secret = self.0.to_secret_string();
        encrypt_to_passphrase(secret.as_bytes(), pass)
    }

    /// Unlock: decrypts `identity.age` and parses the identity. Content
    /// that decrypts but is not an identity is `Corrupt`.
    pub fn open_with_passphrase(ciphertext: &[u8], pass: &Passphrase) -> Result<Self, CryptoError> {
        let secret = decrypt_with_passphrase(ciphertext, pass)?;
        let text = std::str::from_utf8(&secret).map_err(|_| CryptoError::Corrupt)?;
        let identity = x25519::Identity::parse(text).ok_or(CryptoError::Corrupt)?;
        Ok(Self(Box::new(identity)))
    }
}

/// Encrypts `secret` to a passphrase: one scrypt stanza as the only
/// recipient, as age requires, at this run's work factor.
pub fn encrypt_to_passphrase(secret: &[u8], pass: &Passphrase) -> Result<Ciphertext, CryptoError> {
    let recipients = age_v1::Recipients::Passphrase {
        passphrase: pass.as_bytes(),
        log_n: scrypt_policy().encrypt,
    };
    encrypt(&recipients, secret)
}

/// Encrypts `secret` to X25519 recipients: the vault recipient for
/// `vault.age`.
pub fn encrypt_to_recipients(
    secret: &[u8],
    recipients: &[x25519::Recipient],
) -> Result<Ciphertext, CryptoError> {
    if recipients.is_empty() {
        return Err(CryptoError::NoRecipients);
    }
    encrypt(&age_v1::Recipients::X25519(recipients), secret)
}

fn encrypt(recipients: &age_v1::Recipients<'_>, secret: &[u8]) -> Result<Ciphertext, CryptoError> {
    if secret.len() > MAX_PLAINTEXT {
        return Err(CryptoError::TooLarge);
    }
    age_v1::encrypt(recipients, secret)
        .map(Ciphertext)
        .map_err(|e| map_error(e, Expect::Key))
}

/// Decrypts a passphrase-encrypted file. A file with any other stanza is
/// `NotForThisKey` (or `Corrupt` if it mixes scrypt with other stanzas,
/// which age forbids).
pub fn decrypt_with_passphrase(
    ciphertext: &[u8],
    pass: &Passphrase,
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    // A file asking for more than this run allows is refused before any
    // scrypt work: more could exceed locked memory and abort.
    let identity = age_v1::Identity::Passphrase {
        passphrase: pass.as_bytes(),
        max_log_n: scrypt_policy().max_decrypt,
    };
    decrypt(ciphertext, &identity, Expect::Passphrase)
}

/// Decrypts a file encrypted to `identity` (`vault.age`).
pub fn decrypt_with_identity(
    ciphertext: &[u8],
    identity: &VaultIdentity,
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    decrypt(
        ciphertext,
        &age_v1::Identity::X25519(&identity.0),
        Expect::Key,
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Expect {
    Passphrase,
    Key,
}

fn decrypt(
    ciphertext: &[u8],
    identity: &age_v1::Identity<'_>,
    expect: Expect,
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    if ciphertext.len() > MAX_CIPHERTEXT {
        return Err(CryptoError::TooLarge);
    }
    // The plaintext comes back in a zeroizing buffer of exact size; nothing
    // is returned unless the whole file authenticated.
    age_v1::decrypt(identity, ciphertext).map_err(|e| map_error(e, expect))
}

/// age's error to Crystal's. Exhaustive, so a new age error needs a
/// decision here. A passphrase identity finds no stanza in a key file, and
/// a key finds none in a passphrase file: both are `NotForThisKey`.
fn map_error(e: age_v1::Error, expect: Expect) -> CryptoError {
    use age_v1::Error as E;
    match e {
        E::DecryptionFailed => match expect {
            Expect::Passphrase => CryptoError::WrongPassphrase,
            Expect::Key => CryptoError::NotForThisKey,
        },
        E::NoMatch => CryptoError::NotForThisKey,
        E::ExcessiveWork => CryptoError::WorkFactorTooHigh,
        E::InvalidHeader | E::InvalidMac | E::InvalidPayload => CryptoError::Corrupt,
        E::TooLarge => CryptoError::TooLarge,
        E::NoRecipients => CryptoError::NoRecipients,
        E::TooManyRecipients => CryptoError::EncryptFailed,
        E::Random => CryptoError::RandomFailed,
    }
}

#[cfg(test)]
mod tests;
