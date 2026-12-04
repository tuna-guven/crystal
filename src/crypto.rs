//! Crypto boundary: the age identity and encrypt/decrypt of the vault blob.
//! Plaintext above this module, ciphertext below.
//!
//! Everything goes through the `age` crate (decision 0093), and this is
//! the only module that calls it; the files are plain age files. The vault
//! key is an `age::pq` identity (hybrid ML-KEM-768 + X25519); passphrases
//! are age's scrypt stanza. This module adds four things on top:
//! Crystal's scrypt policy (decision 0027), size limits checked before age
//! parses or allocates anything, error values that carry no text from the
//! input (age's own errors are matched by variant and dropped, never
//! formatted: their messages are translated text age loads on demand), and
//! types that keep secrets from reaching Debug, Display, Clone or serde.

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
        clippy::cast_possible_truncation,
        // Decision 0093: no error is dropped unseen (`let _ =`, `.ok();`).
        clippy::let_underscore_must_use,
        clippy::unused_result_ok
    )
)]

use std::fmt;
use std::io::{Read, Write};

use age::secrecy::{ExposeSecret, SecretString};
use rustix::io::Errno;
use rustix::rand::{GetRandomFlags, getrandom};
use zeroize::Zeroizing;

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
/// milliseconds, and fuzz builds (`cfg(fuzzing)`, set only by cargo-fuzz)
/// decrypt at most log N 4, so no input makes a run slow; the binary has
/// no way to lower the factor.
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
        let policy = *POLICY.get_or_init(|| {
            policy_for(rustix::process::getrlimit(rustix::process::Resource::Memlock).maximum)
        });
        #[cfg(fuzzing)]
        let policy = ScryptPolicy {
            max_decrypt: 4,
            ..policy
        };
        policy
    }
}

/// Why encryption or decryption failed: one variant per real cause
/// (decision 0096), each shown as one sentence of Crystal's own text.
/// age's errors are matched by variant (the payload by `io::ErrorKind`)
/// and dropped; their text is never read. Only numbers that describe the
/// cause are carried (a scrypt work factor); never file contents or
/// passphrases.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CryptoError {
    /// age `DecryptionFailed` on a passphrase file: the scrypt stanza did
    /// not open. A bit flip in that stanza looks exactly the same: age's
    /// format cannot tell them apart.
    WrongPassphrase,
    /// age `NoMatchingKeys` with a passphrase: the file has no scrypt
    /// stanza.
    NoPassphraseStanza,
    /// age `NoMatchingKeys` with the vault key: no stanza opens with it.
    /// A `pq` stanza for another key and a damaged one look the same: age
    /// tries the next stanza when HPKE `Open` fails (the age spec), so
    /// neither is told apart.
    NotForThisKey,
    /// age `ExcessiveWork`: the file asks for scrypt work 2^`required`,
    /// above this run's limit 2^`allowed` (`ScryptPolicy::max_decrypt`),
    /// refused before any scrypt work, so a planted file cannot make
    /// unlock run for minutes or exhaust locked memory.
    WorkFactorTooHigh { required: u8, allowed: u8 },
    /// age `InvalidHeader`: a malformed header or stanza, or a scrypt
    /// stanza mixed with other stanzas.
    BadHeader,
    /// age `InvalidMac`: the header's MAC does not match.
    BadMac,
    /// age `UnknownFormat`: not an age v1 file.
    NotAge,
    /// age `Io` while reading the header or the 16-byte payload nonce
    /// that follows it, `UnexpectedEof`.
    HeaderTruncated,
    /// age `Io` while reading the header, any other kind.
    HeaderReadFailed,
    /// An age error Crystal's calls never cause (`DecryptionFailed` from a
    /// `pq` identity, `KeyDecryptionFailed`, `EncryptedIdentities`), or a
    /// variant age adds later: a refusal.
    AgeUnexpected,
    /// Reading the payload: `UnexpectedEof`, the stream ends before its
    /// last chunk.
    PayloadTruncated,
    /// Reading the payload: `InvalidData`, a chunk failed authentication
    /// (damaged, changed, or an empty or extra last chunk).
    PayloadDamaged,
    /// Reading the payload: any other `io::ErrorKind`.
    PayloadReadFailed,
    /// The ciphertext is over `MAX_CIPHERTEXT`, refused before age reads it.
    CiphertextTooLarge,
    /// The plaintext is over `MAX_PLAINTEXT`, refused before encrypting.
    PlaintextTooLarge,
    /// `identity.age` decrypted, but its contents are not a `pq` identity.
    NotAVaultKey,
    /// The kernel's random generator (the getrandom syscall) did not
    /// answer. Crystal never makes a key, a file key, a nonce or a salt
    /// without it: `require_kernel_random` checks it before every
    /// operation that draws random bytes, and the operation stops.
    RandomFailed,
    /// age `MissingRecipients`, or an empty list given to
    /// `encrypt_to_recipients`.
    NoRecipients,
    /// age refused the recipients together (`MixedRecipientAndPassphrase`,
    /// `IncompatibleRecipients`, `InvalidRecipientLabels`,
    /// `LegacyEncryptionDisabled`). Cannot happen with Crystal's
    /// recipients.
    RecipientsRefused,
    /// age `Io` while encrypting, or writing the encrypted output into
    /// memory failed.
    EncryptWriteFailed,
    /// A passphrase that is not UTF-8, which age cannot take. `Passphrase`
    /// admits only UTF-8, so this cannot happen.
    PassphraseNotText,
}

impl fmt::Display for CryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::WrongPassphrase => "wrong passphrase",
            Self::NoPassphraseStanza => "the file is not encrypted to a passphrase",
            Self::NotForThisKey => "no stanza in the file opens with this vault's key",
            Self::WorkFactorTooHigh { required, allowed } => {
                return write!(
                    f,
                    "the passphrase file asks for scrypt work 2^{required}, above this device's \
                     limit 2^{allowed} (a higher RLIMIT_MEMLOCK raises it; see \
                     docs/guide/setup.md)"
                );
            }
            Self::BadHeader => "the age header is malformed",
            Self::BadMac => "the age header's MAC does not match: the header was changed",
            Self::NotAge => "the file is not an age v1 file",
            Self::HeaderTruncated => "the file ends before its encrypted payload starts",
            Self::HeaderReadFailed => "reading the age header failed",
            Self::AgeUnexpected => "age reported an error Crystal does not expect here",
            Self::PayloadTruncated => "the encrypted payload is cut short",
            Self::PayloadDamaged => {
                "a payload chunk failed authentication: the file was damaged or changed"
            }
            Self::PayloadReadFailed => "reading the encrypted payload failed",
            Self::CiphertextTooLarge => {
                "the encrypted file is over Crystal's size limit (32 MiB of notes)"
            }
            Self::PlaintextTooLarge => "the vault's contents are over 32 MiB, too large to encrypt",
            Self::NotAVaultKey => "identity.age opened but holds no valid vault key",
            Self::RandomFailed => {
                "the kernel's random generator did not answer; nothing was made or encrypted"
            }
            Self::NoRecipients => "no recipients to encrypt to",
            Self::RecipientsRefused => "age refused to combine these recipients",
            Self::EncryptWriteFailed => "writing the encrypted output failed",
            Self::PassphraseNotText => "the passphrase is not valid UTF-8",
        };
        f.write_str(text)
    }
}

impl std::error::Error for CryptoError {}

/// Bytes produced by age encryption. The field is private and the only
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

    /// The passphrase as age takes it: a `SecretString`, wiped on drop. One
    /// copy of exactly its length, so no reallocation leaves another
    /// behind. None cannot happen: `new` and `generate` admit only UTF-8.
    fn secret(&self) -> Option<SecretString> {
        let text = std::str::from_utf8(&self.0).ok()?;
        Some(SecretString::from(text.to_owned()))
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

/// The vault's identity: an `age::pq` key, ML-KEM-768 and X25519
/// combined (X-Wing). Only ever on the heap; the key type (x-wing's
/// `DecapsulationKey`, `zeroize` feature on through hpke) wipes itself
/// when dropped. Its text form leaves this type only sealed into
/// `identity.age`, and it has no Debug, Display, Clone or Serialize.
///
/// Not a `secrecy::SecretBox` as #8 first proposed (decision 0013): the
/// identity wipes itself on drop, which is what `SecretBox` would add.
pub struct VaultIdentity(Box<age::pq::Identity>);

assert_not_impl!(VaultIdentity: fmt::Debug, fmt::Display, serde::Serialize, Clone);

/// The vault's recipient (public key), kept for the session so each save
/// can seal `vault.age` after the identity is wiped. Private data
/// (decision 0044): no Debug, Display, Clone or Serialize, so it cannot
/// reach a message, a log or a file. The key never leaves this type: the
/// only thing it does is encrypt. hpke's public key has no wipe of its
/// own; `zalloc` wipes its box when it is freed.
pub struct VaultRecipient(Box<age::pq::Recipient>);

assert_not_impl!(VaultRecipient: fmt::Debug, fmt::Display, serde::Serialize, Clone);

impl VaultRecipient {
    /// Encrypts `secret` to the vault's recipient, for `vault.age`.
    pub fn encrypt(&self, secret: &[u8]) -> Result<Ciphertext, CryptoError> {
        encrypt_to_recipients(secret, &[&self.0])
    }

    /// Encrypts `secret` to this recipient and `next`: the `vault.age`
    /// that `crystal passwd` writes while it moves the vault to a new
    /// identity, which opens with either (decision 0065). Both are `pq`
    /// recipients, which age combines; no copy of either is made.
    pub fn encrypt_with(
        &self,
        next: &VaultRecipient,
        secret: &[u8],
    ) -> Result<Ciphertext, CryptoError> {
        encrypt_to_recipients(secret, &[&self.0, &next.0])
    }
}

/// Checks that the kernel's random generator answers, before age draws
/// from it. age takes its random bytes (keys, file keys, nonces, salts,
/// the grease stanza) through the `getrandom` crate, the same getrandom
/// syscall with flags 0, and panics if it fails instead of returning an
/// error. This check turns that into `RandomFailed`, so the caller stops
/// with a message and writes nothing. The syscall with flags 0 fails only
/// if the kernel lacks it or seccomp denied it, which it never does, so
/// once it answers here age's own call gets the same answer; should age's
/// draw fail anyway, its panic ends the process through the panic hook
/// (decision 0093). Either way no operation goes on without the kernel's
/// random bytes.
fn require_kernel_random() -> Result<(), CryptoError> {
    let mut probe = [0u8; 32];
    fill_random(&mut probe).map_err(|_| CryptoError::RandomFailed)
}

impl VaultIdentity {
    /// A new random identity: age's `pq::Identity::generate`, 32 seed
    /// bytes from the kernel's generator (the getrandom syscall, through
    /// the `getrandom` crate). `RandomFailed` if the kernel's generator
    /// does not answer (`require_kernel_random`): no key is made without it.
    pub fn generate() -> Result<Self, CryptoError> {
        require_kernel_random()?;
        Ok(Self(Box::new(age::pq::Identity::generate())))
    }

    /// A fixed key for the fuzz targets (`cfg(fuzzing)` only, decision
    /// 0062), made once with Go age's `age-keygen -pq`; never a vault's.
    #[cfg(fuzzing)]
    pub fn fixed_for_fuzzing() -> Self {
        const KEY: &str =
            "AGE-SECRET-KEY-PQ-1LVLFQQ0A2YASWD32C8W45CX3MW9XPQTTNJZ466FGC93JLHURHLXSAFAXYU";
        match KEY.parse() {
            Ok(identity) => Self(Box::new(identity)),
            Err(_) => unreachable!("a valid pq identity"),
        }
    }

    /// The public key `vault.age` is encrypted to; the tests compare it.
    /// Crystal itself keeps only `vault_recipient` (decision 0044).
    #[cfg(test)]
    pub fn recipient(&self) -> age::pq::Recipient {
        self.0.to_public()
    }

    /// The recipient to keep for saving once the identity is wiped.
    pub fn vault_recipient(&self) -> VaultRecipient {
        VaultRecipient(Box::new(self.0.to_public()))
    }

    /// `identity.age`: the identity's age string (`AGE-SECRET-KEY-PQ-1…`),
    /// encrypted to the passphrase alone. The string is a `SecretString`,
    /// wiped when it goes out of scope.
    pub fn seal_with_passphrase(&self, pass: &Passphrase) -> Result<Ciphertext, CryptoError> {
        let secret = self.0.to_string();
        encrypt_to_passphrase(secret.expose_secret().as_bytes(), pass)
    }

    /// Unlock: decrypts `identity.age` and parses the identity. Content
    /// that decrypts but is not a `pq` identity is `NotAVaultKey`.
    pub fn open_with_passphrase(ciphertext: &[u8], pass: &Passphrase) -> Result<Self, CryptoError> {
        let secret = decrypt_with_passphrase(ciphertext, pass)?;
        let text = std::str::from_utf8(&secret).map_err(|_| CryptoError::NotAVaultKey)?;
        let identity = text
            .parse::<age::pq::Identity>()
            .map_err(|_| CryptoError::NotAVaultKey)?;
        Ok(Self(Box::new(identity)))
    }
}

/// Encrypts `secret` to a passphrase: one scrypt stanza as the only
/// recipient, as age requires, at this run's fixed work factor (age's
/// timed default is overwritten before use).
pub fn encrypt_to_passphrase(secret: &[u8], pass: &Passphrase) -> Result<Ciphertext, CryptoError> {
    let passphrase = pass.secret().ok_or(CryptoError::PassphraseNotText)?;
    let mut recipient = age::scrypt::Recipient::new(passphrase);
    recipient.set_work_factor(scrypt_policy().encrypt);
    encrypt(&[&recipient], secret)
}

/// Encrypts `secret` to `pq` recipients: the vault recipient for
/// `vault.age`, two during `crystal passwd`.
fn encrypt_to_recipients(
    secret: &[u8],
    recipients: &[&age::pq::Recipient],
) -> Result<Ciphertext, CryptoError> {
    if recipients.is_empty() {
        return Err(CryptoError::NoRecipients);
    }
    let recipients: Vec<&dyn age::Recipient> = recipients
        .iter()
        .map(|r| *r as &dyn age::Recipient)
        .collect();
    encrypt(&recipients, secret)
}

/// age's `Encryptor` over whole buffers: the header (with age's random
/// grease stanza when there is no scrypt stanza), the payload nonce, then
/// the STREAM chunks, written into one `Vec`. The plaintext is checked
/// against `MAX_PLAINTEXT` first.
fn encrypt(recipients: &[&dyn age::Recipient], secret: &[u8]) -> Result<Ciphertext, CryptoError> {
    if secret.len() > MAX_PLAINTEXT {
        return Err(CryptoError::PlaintextTooLarge);
    }
    require_kernel_random()?;
    let encryptor =
        age::Encryptor::with_recipients(recipients.iter().copied()).map_err(map_encrypt_error)?;
    // Room for the payload and its tags up front; the header and nonce
    // fit in the 64 KiB `MAX_CIPHERTEXT` allows them.
    let room = secret.len() + secret.len() / 4096 + (64 << 10);
    let mut writer = encryptor
        .wrap_output(Vec::with_capacity(room))
        .map_err(|_| CryptoError::EncryptWriteFailed)?;
    writer
        .write_all(secret)
        .map_err(|_| CryptoError::EncryptWriteFailed)?;
    writer
        .finish()
        .map(Ciphertext)
        .map_err(|_| CryptoError::EncryptWriteFailed)
}

/// Decrypts a passphrase-encrypted file. A file with any other stanza is
/// `NoPassphraseStanza` (or `BadHeader` if it mixes scrypt with other
/// stanzas, which age forbids).
pub fn decrypt_with_passphrase(
    ciphertext: &[u8],
    pass: &Passphrase,
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    let passphrase = pass.secret().ok_or(CryptoError::PassphraseNotText)?;
    let mut identity = age::scrypt::Identity::new(passphrase);
    // A file asking for more than this run allows is refused before any
    // scrypt work: more could exceed locked memory and abort. This
    // replaces age's timed maximum.
    identity.set_max_work_factor(scrypt_policy().max_decrypt);
    decrypt(ciphertext, &identity, Expect::Passphrase)
}

/// Decrypts a file encrypted to `identity` (`vault.age`).
pub fn decrypt_with_identity(
    ciphertext: &[u8],
    identity: &VaultIdentity,
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    decrypt(ciphertext, &*identity.0, Expect::Key)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Expect {
    Passphrase,
    Key,
}

/// age's `Decryptor` over a whole buffer. The size is checked before age
/// reads a byte. The plaintext goes straight into a zeroizing buffer as
/// large as the ciphertext (always larger than the plaintext), so it never
/// grows and leaves no copy behind; age authenticates each 64 KiB chunk
/// before handing it out and refuses a truncated or extended payload, and
/// on any error the partial plaintext is dropped, wiped.
fn decrypt(
    ciphertext: &[u8],
    identity: &dyn age::Identity,
    expect: Expect,
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    if ciphertext.len() > MAX_CIPHERTEXT {
        return Err(CryptoError::CiphertextTooLarge);
    }
    let decryptor =
        age::Decryptor::new_buffered(ciphertext).map_err(|e| map_decrypt_error(&e, expect))?;
    let mut reader = decryptor
        .decrypt(std::iter::once(identity))
        .map_err(|e| map_decrypt_error(&e, expect))?;
    let mut plaintext = Zeroizing::new(Vec::with_capacity(ciphertext.len()));
    reader
        .read_to_end(&mut plaintext)
        .map_err(|e| map_payload_error(e.kind()))?;
    Ok(plaintext)
}

/// age's decryption error to Crystal's, by variant only (decision 0096):
/// the error itself is dropped unformatted. `ExcessiveWork` carries age's
/// `required` and this run's own limit (age's `target` is its timed
/// estimate, which Crystal overrides). age marks the enum
/// `non_exhaustive`, so a variant it adds later lands in the last arm, a
/// refusal; read age's changelog on every update
/// (docs/development/roadmap.md, the age review checklist).
fn map_decrypt_error(e: &age::DecryptError, expect: Expect) -> CryptoError {
    use age::DecryptError as E;
    match (e, expect) {
        (E::DecryptionFailed, Expect::Passphrase) => CryptoError::WrongPassphrase,
        (E::NoMatchingKeys, Expect::Passphrase) => CryptoError::NoPassphraseStanza,
        (E::NoMatchingKeys, Expect::Key) => CryptoError::NotForThisKey,
        (E::ExcessiveWork { required, .. }, _) => CryptoError::WorkFactorTooHigh {
            required: *required,
            allowed: scrypt_policy().max_decrypt,
        },
        (E::InvalidHeader, _) => CryptoError::BadHeader,
        (E::InvalidMac, _) => CryptoError::BadMac,
        (E::UnknownFormat, _) => CryptoError::NotAge,
        (E::Io(io), _) if io.kind() == std::io::ErrorKind::UnexpectedEof => {
            CryptoError::HeaderTruncated
        }
        (E::Io(_), _) => CryptoError::HeaderReadFailed,
        // `DecryptionFailed` from a `pq` identity (its failed `Open` is
        // `NoMatchingKeys`), an encrypted identity file (Crystal gives age
        // none), or a variant age adds later.
        _ => CryptoError::AgeUnexpected,
    }
}

/// A payload read error, by the `io::ErrorKind` age gives it: age's
/// message text is never read (some of it is translated on demand).
fn map_payload_error(kind: std::io::ErrorKind) -> CryptoError {
    match kind {
        std::io::ErrorKind::UnexpectedEof => CryptoError::PayloadTruncated,
        std::io::ErrorKind::InvalidData => CryptoError::PayloadDamaged,
        _ => CryptoError::PayloadReadFailed,
    }
}

/// age's encryption error to Crystal's, by variant only. With one `pq`
/// recipient, two in `passwd`, or one scrypt recipient alone, only
/// `MissingRecipients` is reachable, and `encrypt_to_recipients` checks
/// that first; the rest are refusals with their own messages, and a
/// variant age adds later is `AgeUnexpected`.
fn map_encrypt_error(e: age::EncryptError) -> CryptoError {
    use age::EncryptError as E;
    match e {
        E::MissingRecipients => CryptoError::NoRecipients,
        E::MixedRecipientAndPassphrase
        | E::IncompatibleRecipients { .. }
        | E::InvalidRecipientLabels(_)
        | E::LegacyEncryptionDisabled => CryptoError::RecipientsRefused,
        E::Io(_) => CryptoError::EncryptWriteFailed,
        _ => CryptoError::AgeUnexpected,
    }
}

#[cfg(test)]
mod go_age;
#[cfg(test)]
mod tests;
