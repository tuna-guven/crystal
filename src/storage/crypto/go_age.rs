//! Round trips with Go age, the reference implementation
//! (filippo.io/age), so Crystal's files stay plain age in both directions
//! (decision 0093: any age implementation of age 1.3 or later is the
//! recovery path of last resort). Through `crypto` (`super`), which
//! calls the `age` crate: post-quantum (`mlkem768x25519`) and scrypt
//! files, as Crystal writes them.
//!
//! Ignored by `cargo test`: they need Go age 1.3 or later on PATH (`age`,
//! `age-keygen`, and `age-plugin-batchpass`, which reads a passphrase from
//! `AGE_PASSPHRASE` instead of a terminal). `scripts/check-go-age.sh`
//! checks the tools and runs them; run it on every update of the `age`
//! crate, whenever `src/storage/crypto.rs` changes, and before a release.
//!
//! Test code only: Crystal itself never spawns `age`. Keys, passphrases
//! and plaintexts are throwaway test values, written in a 0700 directory
//! under `target/unit-go-age/`.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use zeroize::Zeroizing;

use age::secrecy::{ExposeSecret, SecretString};

use super::{Expect, Passphrase, VaultIdentity, decrypt, encrypt, encrypt_to_recipients};
use crate::notes::model::{Note, NoteId, NoteText, VaultId};
use crate::storage::crypto;
use crate::storage::vault::codec::{FORMAT, VaultContents};
use crate::storage::vault::format;

const NEEDS_GO_AGE: &str = "needs Go age 1.3+ on PATH: scripts/check-go-age.sh";

/// age's STREAM chunk: 64 KiB of plaintext.
const CHUNK_SIZE: usize = 64 << 10;

/// Empty, one byte, around one chunk, and whole multiples of a chunk: the
/// STREAM edges (as in `super::tests`).
const SIZES: [usize; 8] = [
    0,
    1,
    CHUNK_SIZE - 1,
    CHUNK_SIZE,
    CHUNK_SIZE + 1,
    2 * CHUNK_SIZE,
    3 * CHUNK_SIZE,
    3 * CHUNK_SIZE + 5,
];

/// The work factor age uses in tests here (fast), and the one every
/// passphrase file Crystal writes uses (decision 0066), which Go age
/// accepts up to its default maximum of 22.
const FAST_LOG_N: u8 = 10;
const REAL_LOG_N: u8 = 20;

/// The passphrase for every scrypt file here, in the form Crystal
/// generates (decision 0097): 10 BIP39 words joined by spaces.
const PASS: &str = "orbit velvet cable plunge mixed sugar vacant rookie glove tunnel";

/// Go age's default largest work factor, accepted here too, so files at
/// Crystal's real factor open in test builds (whose own policy stops at
/// log N 14).
const GO_MAX_LOG_N: u8 = 22;

/// A passphrase file at work factor `log_n`, through age's scrypt
/// recipient and `crypto`'s encryption.
fn crystal_encrypt_pass(log_n: u8, plaintext: &[u8]) -> Vec<u8> {
    let pass = SecretString::from(PASS.to_owned());
    let mut recipient = age::scrypt::Recipient::new(pass);
    recipient.set_work_factor(log_n);
    encrypt(&[&recipient], plaintext).unwrap().0
}

/// `crypto`'s decryption of a passphrase file, accepting Go age's
/// largest default work factor.
fn crystal_decrypt_pass(file: &[u8]) -> Zeroizing<Vec<u8>> {
    let mut identity = age::scrypt::Identity::new(SecretString::from(PASS.to_owned()));
    identity.set_max_work_factor(GO_MAX_LOG_N);
    decrypt(file, &identity, Expect::Passphrase).unwrap()
}

fn plaintext_of(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 253) as u8).collect()
}

/// A fresh, private directory for `test`.
fn work_dir(test: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/unit-go-age")
        .join(test);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

/// Writes `bytes` to a new file readable by the owner alone.
fn write_private(path: &Path, bytes: &[u8]) {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .unwrap();
    file.write_all(bytes).unwrap();
}

/// A Go age tool with no passphrase settings from the caller's
/// environment and no terminal input.
fn tool(name: &str) -> Command {
    let mut cmd = Command::new(name);
    for var in [
        "AGE_PASSPHRASE",
        "AGE_PASSPHRASE_FD",
        "AGE_PASSPHRASE_WORK_FACTOR",
        "AGE_PASSPHRASE_MAX_WORK_FACTOR",
    ] {
        cmd.env_remove(var);
    }
    cmd.stdin(Stdio::null());
    cmd
}

/// `cmd` with the batchpass plugin's passphrase (and, for encrypting, its
/// work factor).
fn with_pass(mut cmd: Command, log_n: Option<u8>) -> Command {
    cmd.env("AGE_PASSPHRASE", PASS);
    if let Some(log_n) = log_n {
        cmd.env("AGE_PASSPHRASE_WORK_FACTOR", log_n.to_string());
    }
    cmd
}

/// Runs `cmd` and returns its stdout; panics with its stderr (age's own
/// message, never a key) if it fails or cannot start.
fn run(mut cmd: Command) -> Vec<u8> {
    let out = cmd
        .output()
        .unwrap_or_else(|e| panic!("cannot run {:?} ({e}): {NEEDS_GO_AGE}", cmd.get_program()));
    assert!(
        out.status.success(),
        "{:?} failed: {}",
        cmd.get_args().collect::<Vec<_>>(),
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

/// `age-keygen -y`: the recipient of the identity file at `path`.
fn go_recipient(path: &Path) -> String {
    let mut cmd = tool("age-keygen");
    cmd.arg("-y").arg(path);
    let out = String::from_utf8(run(cmd)).unwrap();
    out.trim_end().to_owned()
}

/// `age -d -i key file`: Go age decrypts `file` with the identity file at
/// `key`.
fn go_decrypt(key: &Path, file: &Path) -> Zeroizing<Vec<u8>> {
    let mut cmd = tool("age");
    cmd.arg("-d").arg("-i").arg(key).arg(file);
    Zeroizing::new(run(cmd))
}

/// `age -d -j batchpass file`: Go age decrypts a passphrase file.
fn go_decrypt_pass(file: &Path) -> Zeroizing<Vec<u8>> {
    let mut cmd = tool("age");
    cmd.arg("-d").arg("-j").arg("batchpass").arg(file);
    Zeroizing::new(run(with_pass(cmd, None)))
}

/// `age -e -r … -o out input`: Go age encrypts to `recipients`.
fn go_encrypt(recipients: &[String], input: &Path, out: &Path) {
    let mut cmd = tool("age");
    cmd.arg("-e");
    for r in recipients {
        cmd.arg("-r").arg(r);
    }
    cmd.arg("-o").arg(out).arg(input);
    run(cmd);
}

/// `age -e -j batchpass -o out input` at work factor `log_n`.
fn go_encrypt_pass(log_n: u8, input: &Path, out: &Path) {
    let mut cmd = tool("age");
    cmd.arg("-e").arg("-j").arg("batchpass");
    cmd.arg("-o").arg(out).arg(input);
    run(with_pass(cmd, Some(log_n)));
}

/// A Crystal vault key, written as an age identity file for Go age. Go
/// age's `age-keygen -y` must give the recipient Crystal derives.
fn crystal_key(dir: &Path, name: &str) -> (VaultIdentity, PathBuf) {
    let identity = VaultIdentity::generate().unwrap();
    let path = dir.join(name);
    let mut line = Zeroizing::new(identity.0.to_string().expose_secret().to_owned());
    line.push('\n');
    write_private(&path, line.as_bytes());
    assert_eq!(go_recipient(&path), identity.recipient().to_string());
    (identity, path)
}

/// A Go age post-quantum identity from `age-keygen -pq`, read by Crystal:
/// its secret key line parses, and gives the recipient Go age prints.
fn go_key(dir: &Path, name: &str) -> (VaultIdentity, String) {
    let path = dir.join(name);
    let mut cmd = tool("age-keygen");
    cmd.arg("-pq").arg("-o").arg(&path).stderr(Stdio::null());
    run(cmd);
    let text = Zeroizing::new(fs::read_to_string(&path).unwrap());
    let line = text
        .lines()
        .find(|l| l.starts_with("AGE-SECRET-KEY-PQ-1"))
        .expect("age-keygen wrote a post-quantum secret key line");
    let identity = VaultIdentity(Box::new(line.parse().unwrap()));
    let recipient = go_recipient(&path);
    assert_eq!(identity.recipient().to_string(), recipient);
    (identity, recipient)
}

// Crystal encrypts, Go age decrypts: mlkem768x25519 to one and to three keys at
// every STREAM edge, each key opening it; then passphrase files at the
// fast work factor and, once, at Crystal's real one.
#[test]
#[ignore = "needs Go age 1.3+ on PATH: scripts/check-go-age.sh"]
fn go_age_opens_what_crystal_writes() {
    let dir = work_dir("crystal-writes");
    let keys: Vec<_> = (0..3)
        .map(|i| crystal_key(&dir, &format!("key{i}.txt")))
        .collect();
    let recipients: Vec<_> = keys.iter().map(|(k, _)| k.recipient()).collect();
    let refs: Vec<_> = recipients.iter().collect();
    for len in SIZES {
        let plaintext = plaintext_of(len);
        for n in [1, 3] {
            let path = dir.join(format!("pq-{n}-{len}.age"));
            let file = encrypt_to_recipients(&plaintext, &refs[..n]).unwrap();
            write_private(&path, file.as_bytes());
            for (_, key) in &keys[..n] {
                assert!(*go_decrypt(key, &path) == plaintext, "{len} to {n}");
            }
        }
    }
    for (len, log_n) in [
        (0, FAST_LOG_N),
        (1, FAST_LOG_N),
        (CHUNK_SIZE + 1, FAST_LOG_N),
        (1, REAL_LOG_N),
    ] {
        let plaintext = plaintext_of(len);
        let path = dir.join(format!("scrypt-{log_n}-{len}.age"));
        write_private(&path, &crystal_encrypt_pass(log_n, &plaintext));
        assert!(*go_decrypt_pass(&path) == plaintext, "{len} at {log_n}");
    }
}

// Go age encrypts, Crystal decrypts: the same sizes, recipients and work
// factors.
#[test]
#[ignore = "needs Go age 1.3+ on PATH: scripts/check-go-age.sh"]
fn crystal_opens_what_go_age_writes() {
    let dir = work_dir("go-writes");
    let keys: Vec<_> = (0..3)
        .map(|i| go_key(&dir, &format!("key{i}.txt")))
        .collect();
    let recipients: Vec<String> = keys.iter().map(|(_, r)| r.clone()).collect();
    for len in SIZES {
        let plaintext = plaintext_of(len);
        let input = dir.join(format!("plain-{len}"));
        write_private(&input, &plaintext);
        for n in [1, 3] {
            let path = dir.join(format!("pq-{n}-{len}.age"));
            go_encrypt(&recipients[..n], &input, &path);
            let file = fs::read(&path).unwrap();
            for (key, _) in &keys[..n] {
                let back = crypto::decrypt_with_identity(&file, key).unwrap();
                assert!(*back == plaintext, "{len} to {n}");
            }
        }
    }
    for (len, log_n) in [
        (0, FAST_LOG_N),
        (1, FAST_LOG_N),
        (CHUNK_SIZE + 1, FAST_LOG_N),
        (1, REAL_LOG_N),
    ] {
        let plaintext = plaintext_of(len);
        let input = dir.join(format!("scrypt-plain-{log_n}-{len}"));
        write_private(&input, &plaintext);
        let path = dir.join(format!("scrypt-{log_n}-{len}.age"));
        go_encrypt_pass(log_n, &input, &path);
        let back = crystal_decrypt_pass(&fs::read(&path).unwrap());
        assert!(*back == plaintext, "{len} at {log_n}");
    }
}

fn text(s: &str) -> NoteText {
    NoteText::from_zeroizing(Zeroizing::new(s.to_owned()))
}

/// A small vault: two notes, one of them spanning several chunks, so the
/// padded plaintext crosses STREAM edges.
fn sample_vault() -> VaultContents {
    VaultContents {
        vault_id: VaultId::from_bytes([7; 32]),
        generation: 3,
        notes: vec![
            Note {
                id: NoteId::from_bytes([1; 16]),
                folder: text(""),
                title: text("short"),
                created: 1,
                modified: 2,
                body: text("pässwörd-free text"),
            },
            Note {
                id: NoteId::from_bytes([2; 16]),
                folder: text("work"),
                title: text("long"),
                created: 3,
                modified: 4,
                body: text(&"line of text\n".repeat(3 * CHUNK_SIZE / 13)),
            },
        ],
    }
}

// A vault's two files, as `crypto` and `vault::format` write them: Go age
// opens identity.age with the passphrase and finds an age identity in it,
// which opens vault.age to the same bytes Crystal decrypts. Then Go age
// seals both again (the key under the passphrase, the vault to the key's
// recipient), and Crystal opens them to the same vault.
#[test]
#[ignore = "needs Go age 1.3+ on PATH: scripts/check-go-age.sh"]
fn vault_files_round_trip_through_go_age() {
    let dir = work_dir("vault");
    let pass = Passphrase::new(Zeroizing::new(PASS.as_bytes().to_vec())).unwrap();
    let identity = VaultIdentity::generate().unwrap();
    let contents = sample_vault();
    let identity_age = dir.join("identity.age");
    let vault_age = dir.join("vault.age");
    write_private(
        &identity_age,
        identity.seal_with_passphrase(&pass).unwrap().as_bytes(),
    );
    let sealed = format::seal(&contents, &identity.vault_recipient()).unwrap();
    write_private(&vault_age, sealed.as_bytes());

    // Crystal to Go age.
    let key_text = go_decrypt_pass(&identity_age);
    assert!(key_text.starts_with(b"AGE-SECRET-KEY-PQ-1"));
    let key = dir.join("key.txt");
    write_private(&key, &key_text);
    let padded = go_decrypt(&key, &vault_age);
    let ours = crypto::decrypt_with_identity(sealed.as_bytes(), &identity).unwrap();
    assert!(*padded == *ours, "Go age and Crystal disagree on vault.age");

    // Go age to Crystal.
    let padded_path = dir.join("vault.padded");
    write_private(&padded_path, &padded);
    let identity_again = dir.join("identity-go.age");
    let vault_again = dir.join("vault-go.age");
    go_encrypt_pass(FAST_LOG_N, &key, &identity_again);
    go_encrypt(&[go_recipient(&key)], &padded_path, &vault_again);
    let reopened =
        VaultIdentity::open_with_passphrase(&fs::read(&identity_again).unwrap(), &pass).unwrap();
    let back = format::open(&fs::read(&vault_again).unwrap(), &reopened, FORMAT).unwrap();
    assert!(back.vault_id == contents.vault_id);
    assert_eq!(back.generation, contents.generation);
    assert_eq!(back.notes.len(), contents.notes.len());
    for (i, (a, b)) in back.notes.iter().zip(&contents.notes).enumerate() {
        // Compared without printing: assert! shows only the index.
        assert!(a.id == b.id, "note {i}");
        assert!(a.folder.as_str() == b.folder.as_str(), "note {i}");
        assert!(a.title.as_str() == b.title.as_str(), "note {i}");
        assert!(a.body.as_str() == b.body.as_str(), "note {i}");
        assert!(
            a.created == b.created && a.modified == b.modified,
            "note {i}"
        );
    }
}
