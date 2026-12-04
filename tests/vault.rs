//! Acceptance through the real binary: unlock (startup steps 10 and 11), the tamper
//! suite, and the vault commands (`init`, `rm`).
//! Each test makes its own vault with `crystal init` in a fresh HOME,
//! damages one thing, and checks that Crystal refuses it with a fixed
//! message that names no path.
//!
//! Like tests/startup.rs, these need RLIMIT_MEMLOCK at the floor.

mod common;

use common::*;
use std::path::{Path, PathBuf};

/// A HOME with one vault, `diary`, made by `crystal init`; `code(&home)`
/// is its passphrase.
fn home_with_vault(test: &str) -> (PathBuf, PathBuf) {
    let home = private_home(test);
    init_vault(&home, "diary");
    let vault = vault_path(&home, "diary");
    (home, vault)
}

fn vault_path(home: &Path, name: &str) -> PathBuf {
    home.join(".crystal").join(name)
}

fn pass_step(pass: &str) -> Vec<(&'static str, Vec<u8>)> {
    vec![(PROMPT, format!("{pass}\r").into_bytes())]
}

/// Unlocks `name` with `pass` and quits the shell.
fn unlock_ok(home: &Path, name: &str, pass: &str) -> String {
    let prompt = format!("crystal:{name}> ");
    let mut steps = pass_step(pass);
    steps.push((prompt.as_str(), b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock {name}"), home, &steps);
    assert!(ok, "{output}");
    visible(&output)
}

/// Tries to unlock `diary` with its passphrase; it must be refused with a message
/// containing `expected`, and never show HOME's path or the passphrase.
fn assert_refused(home: &Path, expected: &str) {
    let (ok, output) = dialog(
        &format!("'{BIN}' unlock diary"),
        home,
        &pass_step(&code(home)),
    );
    assert!(!ok, "unlocked: {output}");
    assert!(output.contains(expected), "want {expected:?}: {output}");
    assert!(!output.contains("notes unlocked"), "{output}");
    assert_no_leak(home, &output);
}

/// Refused before any prompt, with a message containing `expected`.
fn assert_refused_before_prompt(home: &Path, expected: &str) {
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), home, &[]);
    assert!(!ok, "unlocked: {output}");
    assert!(!output.contains(PROMPT), "prompted: {output}");
    assert!(output.contains(expected), "want {expected:?}: {output}");
    assert_no_leak(home, &output);
}

/// No refusal names a path, the passphrase or the vault name.
fn assert_no_leak(home: &Path, output: &str) {
    let pass = code(home);
    let home = home.to_str().unwrap();
    assert!(!output.contains(home), "path shown: {output}");
    assert!(!output.contains(&pass), "passphrase shown: {output}");
    assert!(!output.contains("diary"), "name shown: {output}");
}

fn flip_last_byte(file: &Path) {
    let mut bytes = std::fs::read(file).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(file, bytes).unwrap();
}

fn truncate(file: &Path) {
    let bytes = std::fs::read(file).unwrap();
    std::fs::write(file, &bytes[..bytes.len() - 1]).unwrap();
}

fn state_dir(home: &Path) -> PathBuf {
    home.join(".local/state/crystal")
}

/// The vault's `<vault_id hex>.gen` in the state directory, found through
/// its pin.
fn vault_counter(home: &Path, name: &str) -> PathBuf {
    let pin = std::fs::read_to_string(state_dir(home).join(format!("{name}.pin"))).unwrap();
    state_dir(home).join(format!("{}.gen", pin.trim_end()))
}

/// The state directory's file names, sorted.
fn state_files(home: &Path) -> Vec<String> {
    let mut files: Vec<String> = std::fs::read_dir(state_dir(home))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    files
}

// ---- unlock and the tamper suite ----

#[test]
fn init_then_unlock() {
    let (home, _) = home_with_vault("unlock_ok");
    let output = unlock_ok(&home, "diary", &code(&home));
    assert!(output.contains("0 notes unlocked"), "{output}");
    assert!(!output.contains(&code(&home)), "{output}");
    // A second unlock works the same.
    unlock_ok(&home, "diary", &code(&home));
}

/// The note under the welcome cow after a wrong passphrase at start.
const TRY_AGAIN: &str = "Wrong passphrase; try again.";

/// Unlocking `name` with `wrong` asks again (decision 0084); Esc there
/// ends Crystal with "cancelled". Neither entry is shown.
fn wrong_then_leave(home: &Path, name: &str, wrong: &str) {
    let steps = [
        (PROMPT, format!("{wrong}\r").into_bytes()),
        (TRY_AGAIN, b"\x1b".to_vec()),
    ];
    let (ok, output) = dialog(&format!("'{BIN}' unlock {name}"), home, &steps);
    assert!(
        !ok && output.contains("passphrase entry cancelled"),
        "{output}"
    );
    assert!(output.contains(TRY_AGAIN), "{output}");
    assert!(!output.contains(wrong), "{output}");
}

/// Decision 0084: a wrong passphrase at start asks again under the
/// welcome cow, and the right one then unlocks in the same run.
#[test]
fn wrong_passphrase_asks_again() {
    let (home, _) = home_with_vault("wrong_pass");
    let steps = [
        (PROMPT, b"not-the-passphrase\r".to_vec()),
        (TRY_AGAIN, format!("{}\r", code(&home)).into_bytes()),
        ("crystal:diary> ", b"quit\r".to_vec()),
    ];
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(
        ok && visible(&output).contains("0 notes unlocked"),
        "{output}"
    );
    assert!(output.contains("Welcome to Crystal"), "{output}");
    assert!(!output.contains("not-the-passphrase"), "{output}");
    assert!(!output.contains(&code(&home)), "{output}");
    wrong_then_leave(&home, "diary", "not-the-passphrase");
}

#[test]
fn refuses_missing_identity() {
    let (home, vault) = home_with_vault("no_identity");
    std::fs::remove_file(vault.join("identity.age")).unwrap();
    assert_refused(&home, "the vault has no identity.age");
}

#[test]
fn refuses_truncated_vault() {
    let (home, vault) = home_with_vault("vault_truncated");
    truncate(&vault.join("vault.age"));
    assert_refused(&home, "vault.age: a payload chunk failed authentication");
}

#[test]
fn refuses_bit_flipped_vault() {
    let (home, vault) = home_with_vault("vault_flipped");
    flip_last_byte(&vault.join("vault.age"));
    assert_refused(&home, "vault.age: a payload chunk failed authentication");
}

/// An older vault.age than this device has seen (the counter is ahead
/// of the file): restored from a backup, or put back by someone else.
/// Crystal explains and asks; anything but `restore` changes nothing.
#[test]
fn older_vault_needs_restore() {
    let (home, _) = home_with_vault("vault_rollback");
    let counter = vault_counter(&home, "diary");
    std::fs::write(&counter, b"2\n").unwrap();
    let question = "Type restore to accept: ";

    let mut steps = pass_step(&code(&home));
    steps.push((question, b"yes\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(
        !ok && output.contains("not restored; nothing was changed"),
        "{output}"
    );
    assert!(
        output.contains(
            "older than the newest version this device has seen (generation 1, last seen 2)"
        ),
        "{output}"
    );
    assert!(output.contains("do not type restore"), "{output}");
    assert!(!output.contains("notes unlocked"), "{output}");
    assert_no_leak(&home, &output);
    assert_eq!(std::fs::read(&counter).unwrap(), b"2\n");

    let mut steps = pass_step(&code(&home));
    steps.push((question, b"restore\r".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(
        ok && visible(&output).contains("The restored vault was accepted"),
        "{output}"
    );
    assert_eq!(std::fs::read(&counter).unwrap(), b"1\n");
    let output = unlock_ok(&home, "diary", &code(&home));
    assert!(!output.contains("older than"), "{output}");
}

/// The `restore` question waits with the decrypted vault in memory, so it
/// has auto-lock's limit (decision 0048), shortened to 3 seconds here:
/// with no key for that long, Crystal quits, accepting nothing. Each key
/// restarts the time: `resto`, one key a second (about 4 seconds in all),
/// is echoed whole before the timeout; without the restart, Crystal would
/// quit mid-word. The next unlock asks again.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses a debug-only test hook")]
fn restore_question_times_out() {
    let (home, _) = home_with_vault("restore_timeout");
    let counter = vault_counter(&home, "diary");
    std::fs::write(&counter, b"2\n").unwrap();
    let question = "Type restore to accept: ";
    let timed_out = "no answer in time: Crystal quit, wiping the vault from memory; \
                     nothing was changed";

    let mut steps = pass_step(&code(&home));
    steps.push((question, b"r".to_vec()));
    for key in [b"e", b"s", b"t", b"o"] {
        steps.push(("", PAUSE_ONE_SECOND.to_vec()));
        steps.push(("", key.to_vec()));
    }
    steps.push((timed_out, Vec::new()));
    let cmd = format!("'{BIN}' unlock --lock-after-for-test 3 diary");
    let (ok, output) = dialog(&cmd, &home, &steps);
    assert!(!ok, "{output}");
    let typed = output.find("resto").expect("every key was echoed");
    assert!(typed < output.find(timed_out).unwrap(), "{output}");
    assert!(!output.contains("notes unlocked"), "{output}");
    assert_no_leak(&home, &output);
    assert_eq!(std::fs::read(&counter).unwrap(), b"2\n");

    // Nothing was accepted: the question comes again.
    let mut steps = pass_step(&code(&home));
    steps.push((question, b"no\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(
        !ok && output.contains("not restored; nothing was changed"),
        "{output}"
    );
    assert_eq!(std::fs::read(&counter).unwrap(), b"2\n");
}

/// Another of your vaults moved in under this name: typed with its own
/// passphrase, it decrypts, but it is not the vault pinned to the name.
#[test]
fn refuses_swapped_vault() {
    let (home, vault) = home_with_vault("vault_swapped");
    let other = init_vault(&home, "other");
    std::fs::rename(&vault, vault_path(&home, "original")).unwrap();
    std::fs::rename(vault_path(&home, "other"), &vault).unwrap();
    // `assert_refused` types `diary.code`.
    std::fs::write(home.join("diary.code"), other).unwrap();
    assert_refused(
        &home,
        "not the vault this name was pinned to on this device",
    );
}

/// A vault with a Syncthing conflict copy is refused; Crystal never merges
/// (decision 0045).
#[test]
fn refuses_sync_conflict() {
    let (home, vault) = home_with_vault("sync_conflict");
    std::fs::copy(
        vault.join("vault.age"),
        vault.join("vault.sync-conflict-20261106-120000-ABCDEFG.age"),
    )
    .unwrap();
    assert_refused_before_prompt(&home, "sync conflict copy");
}

#[test]
fn refuses_unknown_name_before_prompting() {
    let (home, _) = home_with_vault("unknown_name");
    let (ok, output) = dialog(&format!("'{BIN}' unlock work"), &home, &[]);
    assert!(
        !ok && output.contains("there is no vault with that name"),
        "{output}"
    );
    assert!(!output.contains(PROMPT), "prompted: {output}");
}

/// The vault directory itself must be private: a loose mode is refused
/// before any prompt, and Crystal never changes it.
#[test]
fn refuses_vault_directory_with_loose_mode() {
    let (home, vault) = home_with_vault("loose_mode");
    set_mode(&vault, 0o750);
    assert_refused_before_prompt(&home, "the vault directory has mode 750, need 700");
    assert_eq!(mode(&vault), 0o750);
}

/// The scrypt log N in a passphrase-encrypted age file's header.
fn scrypt_log_n(file: &Path) -> u8 {
    let bytes = std::fs::read(file).unwrap();
    let header = String::from_utf8_lossy(&bytes);
    let stanza = header
        .lines()
        .find(|l| l.starts_with("-> scrypt "))
        .unwrap();
    stanza.split(' ').nth(3).unwrap().parse().unwrap()
}

/// decision 0027: every passphrase file is written
/// at log N 20, whatever this device's memlock limit or speed, so every
/// device at the floor opens it.
#[test]
fn passphrase_files_use_log_n_20() {
    let (_, vault) = home_with_vault("scrypt_factor");
    assert_eq!(scrypt_log_n(&vault.join("identity.age")), 20);
}

/// An identity.age asking for log N 21 (2 GiB of scrypt) on a device at
/// the 2 GiB floor, where only 1 GiB may go to scrypt: refused before
/// any scrypt work with a message, never an abort. The work factor is
/// changed in the header text; it is read before any key is derived or
/// the header MAC is checked, so this is the path a real log N 21 file
/// takes.
#[test]
fn refuses_work_factor_beyond_locked_memory() {
    let (home, vault) = home_with_vault("scrypt_too_high");
    let identity = vault.join("identity.age");
    let mut bytes = std::fs::read(&identity).unwrap();
    let line = bytes.windows(10).position(|w| w == b"-> scrypt ").unwrap();
    let end = line + bytes[line..].iter().position(|&b| b == b'\n').unwrap();
    assert_eq!(&bytes[end - 3..end], b" 20");
    bytes[end - 1] = b'1';
    std::fs::write(&identity, bytes).unwrap();
    assert_eq!(scrypt_log_n(&identity), 21);

    let (ok, output) = dialog(
        &format!("prlimit --memlock=2147483648:2147483648 '{BIN}' unlock diary"),
        &home,
        &pass_step(&code(&home)),
    );
    assert!(!ok, "unlocked: {output}");
    assert!(
        output.contains("identity.age: the passphrase file asks for scrypt work 2^21, above this device's limit 2^20"),
        "{output}"
    );
    assert_no_leak(&home, &output);
}

/// Replaces `file` with a FIFO. Crystal must refuse it, never block on it.
fn make_fifo(file: &Path) {
    let _ = std::fs::remove_file(file);
    let ok = std::process::Command::new("mkfifo")
        .arg(file)
        .status()
        .unwrap()
        .success();
    assert!(ok, "mkfifo");
}

/// Replaces `file` with a symlink to a copy of itself next to it.
fn make_symlink(file: &Path) {
    let target = file.with_extension("real");
    std::fs::rename(file, &target).unwrap();
    std::os::unix::fs::symlink(&target, file).unwrap();
}

#[test]
fn refuses_bit_flipped_identity() {
    let (home, vault) = home_with_vault("identity_flipped");
    flip_last_byte(&vault.join("identity.age"));
    assert_refused(&home, "identity.age: a payload chunk failed authentication");
}

#[test]
fn refuses_truncated_identity() {
    let (home, vault) = home_with_vault("identity_truncated");
    truncate(&vault.join("identity.age"));
    assert_refused(&home, "identity.age: a payload chunk failed authentication");
}

/// identity.age from another vault, typed with that vault's passphrase:
/// it opens, but vault.age is not encrypted to that key.
#[test]
fn refuses_identity_of_another_vault() {
    let (home, vault) = home_with_vault("identity_swapped");
    let other = init_vault(&home, "other");
    // `assert_refused` types `diary.code`.
    std::fs::write(home.join("diary.code"), other).unwrap();
    std::fs::copy(
        vault_path(&home, "other").join("identity.age"),
        vault.join("identity.age"),
    )
    .unwrap();
    assert_refused(
        &home,
        "vault.age: no stanza in the file opens with this vault's key",
    );
}

#[test]
fn refuses_oversized_identity() {
    let (home, vault) = home_with_vault("identity_too_large");
    std::fs::write(vault.join("identity.age"), vec![b'x'; (64 << 10) + 1]).unwrap();
    assert_refused(&home, "identity.age is too large");
}

#[test]
fn refuses_identity_that_is_not_a_regular_file() {
    let (home, vault) = home_with_vault("identity_fifo");
    make_fifo(&vault.join("identity.age"));
    assert_refused(
        &home,
        "cannot read the vault's identity.age (not a regular file)",
    );
    let (home, vault) = home_with_vault("identity_symlink");
    make_symlink(&vault.join("identity.age"));
    assert_refused(
        &home,
        "cannot read the vault's identity.age (not a regular file)",
    );
}

#[test]
fn refuses_missing_vault_file() {
    let (home, vault) = home_with_vault("no_vault_file");
    std::fs::remove_file(vault.join("vault.age")).unwrap();
    assert_refused(&home, "the vault has no vault.age");
}

#[test]
fn refuses_vault_file_that_is_not_a_regular_file() {
    let (home, vault) = home_with_vault("vault_fifo");
    make_fifo(&vault.join("vault.age"));
    assert_refused(
        &home,
        "cannot read the vault's vault.age (not a regular file)",
    );
}

/// VERSION is checked before any prompt: missing, a symlink, a FIFO,
/// malformed, or a format this build does not know.
#[test]
fn refuses_bad_version() {
    type Case = (&'static str, fn(&Path), &'static str);
    let cases: [Case; 5] = [
        (
            "version_missing",
            |f| std::fs::remove_file(f).unwrap(),
            "the vault has no VERSION file",
        ),
        (
            "version_symlink",
            make_symlink,
            "the vault's VERSION is not a regular file",
        ),
        (
            "version_fifo",
            make_fifo,
            "the vault's VERSION is not a regular file",
        ),
        (
            "version_malformed",
            |f| std::fs::write(f, b"one\n").unwrap(),
            "the vault's VERSION is malformed",
        ),
        (
            "version_unknown",
            |f| std::fs::write(f, b"3\n").unwrap(),
            "a format this version of Crystal cannot read",
        ),
    ];
    for (test, damage, expected) in cases {
        let (home, vault) = home_with_vault(test);
        damage(&vault.join("VERSION"));
        assert_refused_before_prompt(&home, expected);
    }
}

/// VERSION names the newest blob format the directory may hold: a vault
/// written in format 2 under a VERSION of 1 is refused after decryption.
#[test]
fn refuses_vault_newer_than_its_version() {
    let (home, vault) = home_with_vault("version_older_than_blob");
    std::fs::write(vault.join("VERSION"), b"1\n").unwrap();
    assert_refused(
        &home,
        "the vault's contents are in a newer format than its VERSION file allows",
    );
}

#[test]
fn refuses_corrupt_vault_counter() {
    let (home, _) = home_with_vault("counter_corrupt");
    std::fs::write(vault_counter(&home, "diary"), b"two\n").unwrap();
    assert_refused(
        &home,
        "the vault's generation file in ~/.local/state/crystal is malformed",
    );
}

#[test]
fn refuses_corrupt_pin() {
    let (home, _) = home_with_vault("pin_corrupt");
    std::fs::write(state_dir(&home).join("diary.pin"), b"not hex\n").unwrap();
    assert_refused(
        &home,
        "the vault's .pin file in ~/.local/state/crystal is malformed",
    );
}

/// The vault's pin and counter are gone (a new device, or a wiped state
/// directory): the unlock works, says once that the vault is pinned now
/// and rollback detection starts, and records both so the next unlock
/// says nothing.
#[test]
fn first_unlock_on_a_device_says_so_once() {
    let (home, _) = home_with_vault("first_use");
    let counter = vault_counter(&home, "diary");
    let pin = state_dir(&home).join("diary.pin");
    let pinned = std::fs::read(&pin).unwrap();
    std::fs::remove_file(&counter).unwrap();
    std::fs::remove_file(&pin).unwrap();
    let first = "First unlock of this vault on this device";
    let output = unlock_ok(&home, "diary", &code(&home));
    assert!(output.contains(first), "{output}");
    assert_eq!(std::fs::read(&counter).unwrap(), b"1\n");
    assert_eq!(std::fs::read(&pin).unwrap(), pinned);
    let output = unlock_ok(&home, "diary", &code(&home));
    assert!(!output.contains(first), "{output}");
}

/// A vault synced or restored onto a new device (another HOME) opens
/// there with its passphrase, and is pinned on its first unlock.
#[test]
fn a_vault_copied_to_another_device_opens_there() {
    let (first, vault) = home_with_vault("copy_a");
    let home = private_home("copy_b");
    let data = home.join(".crystal");
    std::fs::create_dir_all(&data).unwrap();
    set_mode(&home.join(".crystal"), 0o700);
    let copy = data.join("diary");
    std::fs::create_dir(&copy).unwrap();
    set_mode(&copy, 0o700);
    for file in std::fs::read_dir(&vault).unwrap() {
        let file = file.unwrap();
        std::fs::copy(file.path(), copy.join(file.file_name())).unwrap();
    }
    let output = unlock_ok(&home, "diary", &code(&first));
    assert!(output.contains("First unlock of this vault"), "{output}");
    assert_eq!(
        std::fs::read(state_dir(&home).join("diary.pin")).unwrap(),
        std::fs::read(state_dir(&first).join("diary.pin")).unwrap()
    );
}

// ---- crystal init ----

/// decision 0097: init shows a generated passphrase, 10 words in age's
/// format, and asks nothing else: no choice, no repeat, no recovery code
/// (roadmap K0), and no `identity.backup.age`. It unlocks, also typed in
/// upper case with hyphens between the words.
#[test]
fn init_shows_a_generated_passphrase() {
    let home = private_home("init_code");
    let pass = init_vault(&home, "diary");
    let dir = vault_path(&home, "diary");
    assert!(!dir.join("identity.backup.age").exists());
    let output = unlock_ok(&home, "diary", &pass);
    assert!(!output.contains(&pass), "{output}");
    let typed = pass.replace(' ', "-").to_uppercase();
    unlock_ok(&home, "diary", &typed);
}

/// Each vault has its own passphrase.
#[test]
fn vaults_have_their_own_passphrases() {
    let (home, _) = home_with_vault("own_passphrases");
    let other = init_vault(&home, "work");
    assert_ne!(other, code(&home));
    unlock_ok(&home, "work", &other);
    wrong_then_leave(&home, "work", &code(&home));
}

// ---- crystal passwd ----

const PASSWD_DONE: &str = "The passphrase and the vault key were changed.";

/// The steps of `crystal passwd diary`: the current passphrase `old`,
/// then Enter at the new one.
fn passwd_steps(old: &str) -> Vec<(&'static str, Vec<u8>)> {
    vec![
        (PROMPT, format!("{old}\r").into_bytes()),
        (NEW_CODE, b"\r".to_vec()),
    ]
}

/// The main story (decision 0065): the new passphrase, generated and
/// shown (decision 0097), unlocks the vault, the old one does not, and
/// the old one is never shown. identity.age and vault.age both change.
#[test]
fn passwd_changes_the_passphrase() {
    let (home, vault) = home_with_vault("passwd");
    let old = code(&home);
    let identity = std::fs::read(vault.join("identity.age")).unwrap();
    let vault_age = std::fs::read(vault.join("vault.age")).unwrap();
    let (ok, output) = dialog(&format!("'{BIN}' passwd diary"), &home, &passwd_steps(&old));
    assert!(ok && output.contains(PASSWD_DONE), "{output}");
    assert!(!output.contains(&old), "{output}");
    let new = shown_code(&output);
    assert_ne!(new, old);
    assert_ne!(std::fs::read(vault.join("identity.age")).unwrap(), identity);
    assert_ne!(std::fs::read(vault.join("vault.age")).unwrap(), vault_age);
    // Two writes of vault.age: generation 1 + 2.
    assert_eq!(
        std::fs::read(vault_counter(&home, "diary")).unwrap(),
        b"3\n"
    );
    unlock_ok(&home, "diary", &new);
    wrong_then_leave(&home, "diary", &old);
    assert_eq!(
        vault_files(&vault),
        ["VERSION", "identity.age", "vault.age"]
    );
}

/// A wrong current passphrase, or a cancel at either screen, changes
/// nothing.
#[test]
fn passwd_refusals_change_nothing() {
    let (home, vault) = home_with_vault("passwd_refused");
    let before = (
        std::fs::read(vault.join("identity.age")).unwrap(),
        std::fs::read(vault.join("vault.age")).unwrap(),
    );
    let unchanged = || {
        assert_eq!(std::fs::read(vault.join("identity.age")).unwrap(), before.0);
        assert_eq!(std::fs::read(vault.join("vault.age")).unwrap(), before.1);
    };

    // A wrong current passphrase ends passwd before a new one is shown
    // (decision 0097), so none can be stored in place of the old.
    let steps = vec![(PROMPT, b"not-the-passphrase\r".to_vec())];
    let (ok, output) = dialog(&format!("'{BIN}' passwd diary"), &home, &steps);
    assert!(
        !ok && output.contains("does not open with this passphrase"),
        "{output}"
    );
    assert!(!output.contains(NEW_CODE), "new passphrase shown: {output}");
    unchanged();

    let all = passwd_steps(&code(&home));
    for cut in 0..all.len() {
        for cancel in [&b"abc\x03"[..], b"\x1b"] {
            let mut steps = all[..cut].to_vec();
            steps.push((all[cut].0, cancel.to_vec()));
            let (ok, output) = dialog(&format!("'{BIN}' passwd diary"), &home, &steps);
            assert!(!ok && output.contains("cancelled"), "step {cut}: {output}");
            unchanged();
        }
    }
    unlock_ok(&home, "diary", &code(&home));
}

/// An older vault than this device has seen: passwd asks for `restore`
/// first, as unlock does; anything else changes nothing.
#[test]
fn passwd_asks_before_accepting_an_older_vault() {
    let (home, vault) = home_with_vault("passwd_older");
    let counter = vault_counter(&home, "diary");
    std::fs::write(&counter, b"5\n").unwrap();
    let identity = std::fs::read(vault.join("identity.age")).unwrap();
    let mut steps = passwd_steps(&code(&home));
    steps.push(("Type restore to accept: ", b"no\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' passwd diary"), &home, &steps);
    // The new passphrase was shown: the refusal says it was not set.
    assert!(
        !ok && output.contains("the passphrase was not changed"),
        "{output}"
    );
    assert_eq!(std::fs::read(vault.join("identity.age")).unwrap(), identity);
    assert_eq!(std::fs::read(&counter).unwrap(), b"5\n");

    steps.pop();
    steps.push(("Type restore to accept: ", b"restore\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' passwd diary"), &home, &steps);
    assert!(ok && output.contains(PASSWD_DONE), "{output}");
    assert_eq!(std::fs::read(&counter).unwrap(), b"3\n");
    unlock_ok(&home, "diary", &shown_code(&output));
}

// ---- crystal rm ----

/// rm deletes one vault; the others still unlock, and the deleted name is
/// unknown afterwards.
#[test]
fn rm_keeps_the_other_vaults() {
    let (home, vault) = home_with_vault("rm_others");
    let other = init_vault(&home, "other");
    let steps = vec![(RM_CONFIRM, b"diary\r".to_vec())];
    let (ok, output) = dialog(&format!("'{BIN}' rm diary"), &home, &steps);
    assert!(ok && output.contains("The vault was deleted."), "{output}");
    assert!(!vault.exists());
    assert!(state_files(&home).contains(&"other.pin".to_owned()));
    assert!(!state_files(&home).contains(&"diary.pin".to_owned()));
    unlock_ok(&home, "other", &other);
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &[]);
    assert!(
        !ok && output.contains("there is no vault with that name"),
        "{output}"
    );
}

/// A cancelled rm (Ctrl+C at the confirmation) deletes nothing.
#[test]
fn rm_cancelled_deletes_nothing() {
    let (home, vault) = home_with_vault("rm_cancel");
    let steps = vec![(RM_CONFIRM, b"dia\x03".to_vec())];
    let (ok, output) = dialog(&format!("'{BIN}' rm diary"), &home, &steps);
    assert!(!ok && output.contains("cancelled"), "{output}");
    assert_eq!(std::fs::read_dir(&vault).unwrap().count(), 3);
    unlock_ok(&home, "diary", &code(&home));
}

// ---- the Crystal shell ----

/// The prompt: drawn in one styled run, so it shows up whole in the
/// output (unstyled spaces on a blank screen are not redrawn, so plain
/// text arrives in pieces).
const SHELL_READY: &str = "crystal:diary> ";

/// What the terminal shows after Crystal left the alternate screen: must
/// hold nothing from the shell.
fn after_leaving(output: &str) -> &str {
    output.rfind("\x1b[?1049l").map_or("", |at| &output[at..])
}

/// Filters combine (decision 0092): the shell prints the one note with
/// the tag and the link; in the search panel, the same filled into Tags
/// and Linked finds only that note, and Enter opens it in the editor
/// (a name still being picked would take Enter instead).
#[test]
fn search_combines_in_the_shell_and_the_panel() {
    let (home, _) = home_with_vault("search_combined");
    let mut steps = pass_step(&code(&home));
    steps.push((
        SHELL_READY,
        b"search --tags demo --linked docs/guide\r".to_vec(),
    ));
    steps.push(("welcome", b"search\r".to_vec()));
    steps.push(("Linked", b"\tdemo\tdocs/guide\r".to_vec()));
    steps.push(("Ctrl+S", b"\x11".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let cmd = format!("stty rows 24 cols 80; exec '{BIN}' unlock --demo-notes-for-test diary");
    let (ok, output) = dialog(&cmd, &home, &steps);
    assert!(ok, "{output}");
    let shown = visible(&output);
    assert!(shown.contains("welcome"), "{shown:?}");
}

/// The shell answers help and unknown commands, quits, and leaves nothing
/// behind on the normal screen.
#[test]
fn shell_help_unknown_and_quit() {
    let (home, _) = home_with_vault("shell_basic");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"help\r".to_vec()));
    steps.push(("Commands:", b"frobnicate now\r".to_vec()));
    steps.push(("unknown command: frobnicate", b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
    assert!(output.contains("crystal:diary>"), "{output}");
    let after = after_leaving(&output);
    for gone in ["crystal:diary", "Commands", "frobnicate", "unlocked"] {
        assert!(!after.contains(gone), "{gone} left on screen: {after:?}");
    }
    assert!(output.contains("\x1b[?2004h"), "bracketed paste on");
    assert!(
        after.contains("\x1b[?2004l") || output.contains("\x1b[?2004l\x1b[?25h"),
        "and off again"
    );
}

/// `lock` (decision 0048) ends the session and asks for the passphrase
/// again in the same process. After unlocking, a new shell starts: what
/// the old one showed (`help`) is gone, and the notes are back.
#[test]
fn lock_asks_again_and_starts_a_new_shell() {
    let (home, _) = home_with_vault("lock");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit plan\r".to_vec()));
    // Enter: Yes is selected first, and the note is Markdown.
    steps.push(("confirm", b"\r".to_vec()));
    steps.push(("Ctrl+S save", b"# Plan\x13".to_vec()));
    steps.push(("Saved.", b"\x11".to_vec()));
    steps.push((SHELL_READY, b"help\r".to_vec()));
    steps.push(("Commands:", b"lock\r".to_vec()));
    steps.push((PROMPT, format!("{}\r", code(&home)).into_bytes()));
    steps.push(("unlocked.", b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
    let relocked = output.rfind(PROMPT).unwrap();
    assert!(relocked > output.find("Commands:").unwrap(), "asked again");
    let after = &output[relocked..];
    assert!(after.contains("notes"), "{after}");
    assert!(after.contains("unlocked."), "{after}");
    assert!(
        !after.contains("Commands:"),
        "the old shell's output: {after}"
    );
    assert!(!after_leaving(&output).contains("Commands:"));
}

/// The lock screen (decision 0048) shows the cow; a wrong passphrase
/// there asks again instead of exiting, and the right one unlocks.
#[test]
fn lock_screen_asks_again_after_a_wrong_passphrase() {
    let (home, _) = home_with_vault("lock_wrong");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"lock\r".to_vec()));
    steps.push(("(oo)", b"wrong passphrase here\r".to_vec()));
    steps.push((
        "Wrong passphrase; try again.",
        format!("{}\r", code(&home)).into_bytes(),
    ));
    steps.push(("unlocked.", b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
    assert!(output.contains("I locked your vault to protect you"));
    assert!(
        !after_leaving(&output).contains("(oo)"),
        "the cow stays off the main screen"
    );
}

/// The lock screen's balloon; the welcome screen shows the same cow
/// (decision 0058), so `(oo)` no longer tells them apart.
const LOCKED: &str = "I locked your vault";

/// The lock screen turns off the bracketed paste and the hidden cursor the
/// shell turned on: a passphrase pasted there arrives as plain keys, not
/// wrapped in `ESC [ 200 ~` (whose ESC would quit Crystal). A whole
/// passphrase arriving in one read, as a paste does, unlocks.
#[test]
fn lock_screen_turns_off_paste_mode_and_shows_the_cursor() {
    let (home, _) = home_with_vault("lock_paste");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"lock\r".to_vec()));
    steps.push((LOCKED, format!("{}\r", code(&home)).into_bytes()));
    steps.push(("unlocked.", b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
    let before = &output[..output.find(LOCKED).unwrap()];
    let last = |s: &str| before.rfind(s).expect(s);
    assert!(last("\x1b[?2004l") > last("\x1b[?2004h"), "paste mode on");
    assert!(last("\x1b[?25h") > last("\x1b[?25l"), "cursor hidden");
    // Mouse reports off after the last frame (decision 0073).
    assert!(last("\x1b[?1002l") > last("\x1b[?2004h"), "mouse reports");
}

/// The wheel on the lock screen arrives as arrow keys (the terminal
/// turns it into them on the alternate screen): skipped, so Crystal
/// stays and the passphrase typed with them unlocks (decision 0074).
#[test]
fn arrows_at_the_lock_screen_are_ignored() {
    let (home, _) = home_with_vault("lock_arrows");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"lock\r".to_vec()));
    let keys = format!("\x1b[A\x1b[A\x1b[B\x1bOB{}\x1b[C\r", code(&home));
    steps.push((LOCKED, keys.into_bytes()));
    steps.push(("unlocked.", b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
}

/// A resize while the passphrase prompt is open leaves it at the top
/// left, under the cow, and keeps the keys typed so far: half the
/// passphrase typed at 80 columns, the rest after the window grew to 100,
/// unlocks. `stty` sets the size, the kernel sends Crystal the SIGWINCH,
/// and `RESIZED` written to the terminal marks when that happened.
#[test]
fn resize_keeps_the_prompt_and_the_keys() {
    let (home, _) = home_with_vault("prompt_resize");
    let pass = code(&home);
    let (first, rest) = pass.split_at(pass.len() / 2);
    let under_the_cow = format!("||\r\n\r\n{PROMPT}");
    let steps = [
        (under_the_cow.as_str(), first.as_bytes().to_vec()),
        ("RESIZED", format!("{rest}\r").into_bytes()),
        (SHELL_READY, b"quit\r".to_vec()),
    ];
    let cmd = format!(
        "stty rows 24 cols 80; (sleep 2; stty rows 40 cols 100 </dev/tty; printf RESIZED >/dev/tty) & exec '{BIN}' unlock diary"
    );
    let (ok, output) = dialog(&cmd, &home, &steps);
    // The shell's prompt (the last step) came: the passphrase opened it.
    assert!(ok, "{output}");
    // Drawn once: a resize does not draw the prompt again.
    let before_shell = &output[..output.find(SHELL_READY).unwrap()];
    assert_eq!(before_shell.matches(PROMPT).count(), 1, "{output}");
}

/// Esc at the lock screen quits Crystal cleanly: exit status 0, the
/// terminal restored, nothing left on the main screen.
#[test]
fn esc_at_the_lock_screen_quits() {
    let (home, _) = home_with_vault("lock_esc");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"lock\r".to_vec()));
    steps.push(("Passphrase: ", b"\x1b".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
    assert!(output.contains("\x1b[?1049l"), "left the alternate screen");
    assert!(!after_leaving(&output).contains("locked"), "{output}");
}

/// Auto-lock (decision 0048), shortened to 2 seconds by the debug-only
/// `--lock-after-for-test`: with no key in the shell, Crystal locks and
/// says why, and the passphrase unlocks again.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses a debug-only test hook")]
fn auto_lock_after_idle_and_unlock_again() {
    let (home, _) = home_with_vault("auto_lock");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, Vec::new()));
    steps.push((
        "5 minutes idle; notes and history were wiped",
        format!("{}\r", code(&home)).into_bytes(),
    ));
    steps.push(("unlocked.", b"quit\r".to_vec()));
    let cmd = format!("'{BIN}' unlock --lock-after-for-test 2 diary");
    let (ok, output) = dialog(&cmd, &home, &steps);
    assert!(ok, "{output}");
    assert!(output.contains("(oo)"), "the lock screen: {output}");
}

/// Each key restarts the idle time (decision 0048): with auto-lock after
/// 3 seconds, `help` typed one key per second (about 4 seconds in all)
/// runs in the shell, and the lock comes only 3 seconds after the last
/// key. If keys did not count, the lock would come mid-word, the rest
/// would land on the lock screen, and `Commands:` would never show.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses a debug-only test hook")]
fn keys_restart_the_idle_time() {
    let (home, _) = home_with_vault("auto_lock_keys");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"h".to_vec()));
    for key in [b"e", b"l", b"p", b"\r"] {
        steps.push(("", PAUSE_ONE_SECOND.to_vec()));
        steps.push(("", key.to_vec()));
    }
    steps.push(("Commands:", Vec::new()));
    steps.push((
        "5 minutes idle; notes and history were wiped",
        b"\x1b".to_vec(),
    ));
    let cmd = format!("'{BIN}' unlock --lock-after-for-test 3 diary");
    let (ok, output) = dialog(&cmd, &home, &steps);
    assert!(ok, "{output}");
    let help = output.find("Commands:").unwrap();
    assert!(
        !output[..help].contains(LOCKED),
        "locked mid-word: {output}"
    );
}

/// Auto-lock in the editor saves unsaved edits first, and the lock screen
/// says so; after unlocking, the note holds them.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses a debug-only test hook")]
fn auto_lock_saves_unsaved_edits_first() {
    let (home, _) = home_with_vault("auto_lock_save");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit plan\r".to_vec()));
    steps.push(("confirm", b"\r".to_vec()));
    steps.push(("Ctrl+S save", b"draft-line".to_vec()));
    steps.push((
        "your unsaved edits were saved first",
        format!("{}\r", code(&home)).into_bytes(),
    ));
    // `search` prints the saved line as written (the editor would draw a
    // cursor into it). The echo holds `draft`, never `draft-`.
    steps.push(("unlocked.", b"search --text draft\r".to_vec()));
    steps.push(("draft-line", b"quit\r".to_vec()));
    let cmd = format!("'{BIN}' unlock --lock-after-for-test 2 diary");
    let (ok, output) = dialog(&cmd, &home, &steps);
    assert!(ok, "{output}");
    // The frame writer skips a cell already showing the same letter, so
    // only the start.
    let locked = output.find("saved first").unwrap();
    assert!(output[locked..].contains("draft-"), "{output}");
}

/// When the save before auto-lock cannot happen (debug-only demo notes are
/// never saved), Crystal still locks, and the lock screen says the edits
/// are lost. Esc there quits.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses a debug-only test hook")]
fn auto_lock_says_when_edits_are_lost() {
    let (home, _) = home_with_vault("auto_lock_lost");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit welcome\r".to_vec()));
    steps.push(("Ctrl+S save", b"x".to_vec()));
    steps.push(("Your edits could NOT be saved", b"\x1b".to_vec()));
    let cmd = format!("'{BIN}' unlock --demo-notes-for-test --lock-after-for-test 2 diary");
    let (ok, output) = dialog(&cmd, &home, &steps);
    assert!(ok, "{output}");
}

/// SIGTSTP from outside (decision 0048) locks first, then stops: while
/// stopped the process is in state T, has left the alternate screen, and
/// has already saved the editor's unsaved text (`vault.age` changed),
/// which only a lock before the stop does; after SIGCONT it shows the lock
/// screen, and the passphrase unlocks.
/// Crystal runs as the shell's background job: `script` stops itself when
/// its own child stops, so that child must stay the shell. A shell
/// without job control keeps Crystal in its process group, so it still
/// reads the terminal, and `wait` returns only when Crystal exits.
#[test]
fn suspend_locks_first_then_stops() {
    let (home, _) = home_with_vault("suspend_lock");
    let cmd = format!(
        "v=.crystal/diary/vault.age; before=$(sha256sum < $v); \
         '{BIN}' unlock diary & p=$!; ( sleep 6; kill -TSTP $p; sleep 1; \
         echo state=$(cut -d' ' -f3 /proc/$p/stat); \
         [ \"$(sha256sum < $v)\" != \"$before\" ] && echo saved=yes || echo saved=no; \
         kill -CONT $p ) & wait $p"
    );
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit plan\r".to_vec()));
    steps.push(("confirm", b"\r".to_vec()));
    // Unsaved text in the editor when SIGTSTP comes.
    steps.push(("Ctrl+S save", b"draft-line".to_vec()));
    steps.push((
        "Locked when Crystal was suspended; your unsaved edits were saved first.",
        format!("{}\r", code(&home)).into_bytes(),
    ));
    steps.push(("unlocked.", b"quit\r".to_vec()));
    let (ok, output) = dialog(&cmd, &home, &steps);
    assert!(ok, "{output}");
    let stopped = output.find("state=T").expect("not stopped");
    let left = output[..stopped]
        .rfind("\x1b[?1049l")
        .expect("alternate screen not left");
    let shell = output.find(SHELL_READY).unwrap();
    assert!(shell < left, "left after the shell ran");
    assert!(
        output[stopped..].starts_with("state=T\r\nsaved=yes"),
        "not saved before the stop: {output}"
    );
    let lock_screen = output.find("Locked when Crystal was suspended").unwrap();
    assert!(
        stopped < lock_screen,
        "the lock screen comes after resuming"
    );
}

#[test]
fn shell_ctrl_d_quits() {
    let (home, _) = home_with_vault("shell_ctrl_d");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"\x04".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
}

/// A paste is text, never keys: a pasted "quit" and Enter do not quit, and
/// a pasted escape sequence is not passed to the terminal.
#[test]
fn shell_paste_is_never_a_command() {
    let (home, _) = home_with_vault("shell_paste");
    let mut steps = pass_step(&code(&home));
    steps.push((
        SHELL_READY,
        b"\x1b[200~quit\r\n\x1b]52;c;aGk=\x07\x1b[201~".to_vec(),
    ));
    steps.push(("]52;c;aGk=", b"\x15help\r".to_vec()));
    steps.push(("Commands:", b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
    assert!(
        !output.contains("\x1b]52"),
        "OSC 52 reached the terminal: {output:?}"
    );
}

/// The read-only commands answer on an empty vault (notes come with the
/// editor; the unit tests in commands.rs cover full vaults).
#[test]
fn shell_commands_on_an_empty_vault() {
    let (home, _) = home_with_vault("shell_commands");
    let mut steps = pass_step(&code(&home));
    // Only cells that change are redrawn, so each step waits for a word
    // the previous answer did not have in the same place.
    steps.push((SHELL_READY, b"ls\r".to_vec()));
    steps.push(("notes yet.", b"search --tags\r".to_vec()));
    steps.push(("tags yet.", b"search --text anything\r".to_vec()));
    steps.push(("found.", b"links\r".to_vec()));
    steps.push(("broken", b"rm nothing\r".to_vec()));
    steps.push(("search).", b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
}

// ---- the viewer (edit, then Ctrl+E) and the clipboard, on fixed notes added in memory by the
// ---- debug-only --demo-notes-for-test (one of them hostile; never saved) ----

/// Runs `crystal --demo-notes-for-test diary` through `steps` after the
/// passphrase.
fn demo(test: &str, steps: &[(&str, &[u8])]) -> String {
    let (home, _) = home_with_vault(test);
    let mut all = pass_step(&code(&home));
    all.extend(steps.iter().map(|(wait, keys)| (*wait, keys.to_vec())));
    let (ok, output) = dialog(
        &format!("'{BIN}' unlock --demo-notes-for-test diary"),
        &home,
        &all,
    );
    assert!(ok, "{output}");
    output
}

/// The OSC 52 sequences in `output`, in order.
fn osc52(output: &str) -> Vec<&str> {
    output
        .match_indices("\x1b]52;c;")
        .map(|(at, _)| {
            let rest = &output[at + 7..];
            &rest[..rest.find('\x07').unwrap_or(rest.len())]
        })
        .collect()
}

/// In the pager: y copies into Crystal's own clipboard, and nothing is
/// ever sent to the system clipboard (no OSC 52, decision 0041); links are
/// followed with n and Enter.
#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "uses the debug-only --demo-notes-for-test"
)]
fn pager_copies_inside_and_follows_links() {
    let output = demo(
        "pager_copy",
        &[
            (SHELL_READY, b"edit welcome\r"),
            ("Ctrl+S save", b"\x05"),
            ("q shell", b"y"),
            ("inside", b"Yn\r"),
            ("Keys", b"q"),
            (SHELL_READY, b"quit\r"),
        ],
    );
    assert!(osc52(&output).is_empty(), "OSC 52 sent: {output:?}");
    assert!(!after_leaving(&output).contains("secret-demo-text"));
}

/// A note holding an OSC 52 sequence of its own cannot set the clipboard:
/// viewing it sends no OSC 52 at all, and its escapes are spelled out.
#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "uses the debug-only --demo-notes-for-test"
)]
fn hostile_note_cannot_set_the_clipboard() {
    let output = demo(
        "hostile_view",
        &[
            (SHELL_READY, b"edit hostile\r"),
            ("Ctrl+S save", b"\x05"),
            ("q shell", b"q"),
            (SHELL_READY, b"quit\r"),
        ],
    );
    assert!(osc52(&output).is_empty(), "{output:?}");
    // The payload is on screen only as text, its ESC and BEL spelled out.
    let shown = visible(&output);
    assert!(shown.contains("<U+001B>]52;c;ZXZpbA==<U+0007>b"), "{shown}");
    assert!(shown.contains("<U+202E>"), "{shown}");
}

/// Clickable links through the binary (decision 0054): the one good
/// target reaches the terminal inside OSC 8 and is closed again; the
/// target with an ESC smuggled in as `&#27;` and the `file:` one never
/// do, and show their address as text.
#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "uses the debug-only --demo-notes-for-test"
)]
fn only_clickable_targets_reach_the_terminal() {
    let output = demo(
        "links_view",
        &[
            (SHELL_READY, b"edit links\r"),
            ("Ctrl+S save", b"\x05"),
            ("previous", b"q"),
            (SHELL_READY, b"quit\r"),
        ],
    );
    let targets: Vec<&str> = output
        .match_indices("\x1b]8;;")
        .map(|(at, _)| {
            let rest = &output[at + 5..];
            &rest[..rest.find("\x1b\\").unwrap_or(rest.len())]
        })
        .collect();
    let opened: Vec<&str> = targets.iter().copied().filter(|t| !t.is_empty()).collect();
    assert_eq!(opened, ["https://example.org/ok"], "{output:?}");
    // The next OSC 8 after it closes it.
    assert!(
        targets
            .windows(2)
            .any(|pair| pair == ["https://example.org/ok", ""]),
        "{output:?}"
    );
    let shown = visible(&output);
    assert!(shown.contains("(file:///etc/passwd)"), "{shown}");
    assert!(
        shown.contains("<U+001B>]8;;https://evil.example<U+0007>"),
        "{shown}"
    );
}

// ---- the editor (decision 0045): new, edit, save, preview ----

/// A string only these tests type, to look for on disk.
const CANARY: &str = "canary-7f3a9c";

/// The files in the vault directory, sorted.
fn vault_files(vault: &Path) -> Vec<String> {
    let mut files: Vec<String> = std::fs::read_dir(vault)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    files
}

/// `new` opens the editor; Ctrl+S saves the note into vault.age, where
/// only ciphertext lands; the next unlock shows it in the viewer
/// (`edit`, then Ctrl+E).
#[test]
fn new_note_is_saved_and_opens_again() {
    let (home, vault) = home_with_vault("editor_new");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit work/plan\r".to_vec()));
    steps.push(("confirm", b"\r".to_vec()));
    steps.push(("Ctrl+S save", format!("hello {CANARY}\x13").into_bytes()));
    steps.push(("Saved.", b"\x11".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
    assert!(!after_leaving(&output).contains(CANARY));

    // Only Crystal's three files, and the text nowhere in them.
    assert_eq!(
        vault_files(&vault),
        ["VERSION", "identity.age", "vault.age"]
    );
    for file in vault_files(&vault) {
        let bytes = std::fs::read(vault.join(&file)).unwrap();
        let found = bytes.windows(CANARY.len()).any(|w| w == CANARY.as_bytes());
        assert!(!found, "{file} holds the note's text");
    }

    // The frame writer skips cells that did not change, so a text can
    // arrive with gaps wherever it covers the same letter of the shell's
    // frame ("hello" over "Type", the last `c` over "commands."). Wait for
    // the pager's status line, the end of its frame, and look for the
    // canary's hex digits, which the shell's frame never shows, without
    // the last one.
    let mut steps = pass_step(&code(&home));
    steps.push(("unlocked.", b"edit work/plan\r".to_vec()));
    steps.push(("Ctrl+S save", b"\x05".to_vec()));
    steps.push(("previous", b"q".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
    let hex = &CANARY["canary-".len()..CANARY.len() - 1];
    assert!(output.contains(hex), "{output}");
}

/// `edit` changes a saved note; Ctrl+E saves it, shows it rendered and
/// returns; Ctrl+Q with unsaved changes saves them, then closes.
#[test]
fn edit_saves_when_leaving_and_previews() {
    let (home, _) = home_with_vault("editor_edit");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit plan\r".to_vec()));
    steps.push(("confirm", b"\r".to_vec()));
    steps.push(("Ctrl+S save", b"# Plan\x13\x11".to_vec()));
    steps.push((SHELL_READY, b"edit plan\r".to_vec()));
    // End of the text, a new line; Ctrl+E saves it, then the preview.
    steps.push(("Ctrl+S save", b"\x1b[B\x1b[F\rdraft-line\x05".to_vec()));
    steps.push(("q shell", b"\x05".to_vec()));
    // Back in the editor, saved: change again and leave, which saves.
    steps.push(("Saved.", b"!\x11".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");

    // Saved: the new line and the "!" typed after it.
    let mut steps = pass_step(&code(&home));
    steps.push(("unlocked.", b"edit plan\r".to_vec()));
    steps.push(("draft-line!", b"\x11".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
}

/// `edit` is live (step LE6): the title says `live`, a line away from
/// the cursor shows its text without its markup, and Ctrl+S saves the
/// Markdown as written: `search` shows it, markup and all.
#[test]
fn live_edit_styles_and_saves_the_markdown() {
    let (home, _) = home_with_vault("editor_live");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit plan\r".to_vec()));
    steps.push(("confirm", b"\r".to_vec()));
    steps.push(("Ctrl+S save", b"# Plan\r**qzx** end\x13\x11".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");

    // Live: the cursor stays on the first line, so the second is styled
    // and never drawn as written. A typed `x` and a save.
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit plan\r".to_vec()));
    steps.push(("live", b"x\x13".to_vec()));
    steps.push(("Saved.", b"\x11".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
    let shown = visible(&output);
    assert!(shown.contains("qzx end"), "{shown:?}");
    assert!(!shown.contains("**qzx**"), "{shown:?}");

    // As written: the markup kept, the `x` saved.
    let mut steps = pass_step(&code(&home));
    // Words are drawn one by one: the waits are on single words.
    steps.push((SHELL_READY, b"search --text Plan\r".to_vec()));
    steps.push(("x#", b"search --text qzx\r".to_vec()));
    steps.push(("**qzx**", b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
    let shown = visible(&output);
    assert!(shown.contains("x# Plan"), "{shown:?}");
    assert!(shown.contains("**qzx** end"), "{shown:?}");
}

/// In the editor's Ctrl+E preview, Ctrl+E on a note a link led to edits
/// that note; the first note's changes were saved by the Ctrl+E that
/// opened the preview.
#[test]
fn preview_edits_the_note_a_link_led_to() {
    let (home, _) = home_with_vault("editor_preview_link");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit omega\r".to_vec()));
    steps.push(("confirm", b"\r".to_vec()));
    steps.push(("Ctrl+S save", b"zz\x13\x11".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");

    // A fresh shell, so "confirm" is alpha's question.
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit alpha\r".to_vec()));
    steps.push(("confirm", b"\r".to_vec()));
    steps.push(("Ctrl+S save", b"see [[omega]]\x13".to_vec()));
    // Saved: preview, follow the link, Ctrl+E edits omega.
    steps.push(("Saved.", b"\x05".to_vec()));
    steps.push(("q shell", b"n\r".to_vec()));
    steps.push(("zz", b"\x05".to_vec()));
    steps.push(("Ctrl+S save", b"!\x13".to_vec()));
    steps.push(("Saved.", b"\x11".to_vec()));
    // A change in alpha: Ctrl+E saves it, so Ctrl+E on omega edits it.
    steps.push((SHELL_READY, b"edit alpha\r".to_vec()));
    steps.push(("Ctrl+S save", b"x\x05".to_vec()));
    steps.push(("q shell", b"n\r".to_vec()));
    steps.push(("!zz", b"\x05".to_vec()));
    steps.push(("Ctrl+S save", b"\x11".to_vec()));
    // Saved with the `x`: `search` prints the line as written.
    steps.push((SHELL_READY, b"search --text xsee\r".to_vec()));
    steps.push(("[[omega]]", b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
}

/// One history and the same keys however a note was reached: Backspace
/// in the viewer goes back across Ctrl+E (alpha's preview, a link to
/// omega, Ctrl+E to edit omega, Ctrl+E again, Backspace: alpha); q in
/// any viewer goes to the shell.
#[test]
fn viewer_keys_are_the_same_however_a_note_was_reached() {
    let (home, _) = home_with_vault("viewer_history");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit omega\r".to_vec()));
    steps.push(("confirm", b"\r".to_vec()));
    steps.push(("Ctrl+S save", b"zz\x13\x11".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");

    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit alpha\r".to_vec()));
    steps.push(("confirm", b"\r".to_vec()));
    steps.push(("Ctrl+S save", b"see [[omega]]\x13".to_vec()));
    // alpha's preview, the link to omega, Ctrl+E edits omega (live).
    steps.push(("Saved.", b"\x05".to_vec()));
    steps.push(("q shell", b"n\r".to_vec()));
    steps.push(("zz", b"\x05".to_vec()));
    // omega's preview: Backspace is alpha's, q the shell.
    steps.push(("live", b"\x05".to_vec()));
    // (Frames draw only what changed: waits are on whole words drawn.)
    steps.push(("q shell", b"\x7f".to_vec()));
    steps.push(("omega", b"q".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
    assert!(
        !visible(&output).contains("first note you opened"),
        "{output}"
    );
}

/// The mouse in the editor (decision 0073): a click places the cursor, a
/// drag selects, a double click a word, a triple click a line, and typing
/// replaces the selection. Reports are turned on
/// only while the editor shows: off in the Ctrl+E preview, off before the
/// lock screen, and never on again in the shell after it. On
/// the demo text note `todo`: `edit` creates only Markdown notes, which
/// open live (mode 1003, no gutter); demo notes are never saved, so the
/// preview shows the edited text, and after unlocking again it is gone.
#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "uses the debug-only --demo-notes-for-test"
)]
fn mouse_clicks_and_drags_in_the_editor_only() {
    const ON: &str = "\x1b[?1002h";
    const OFF: &str = "\x1b[?1002l";
    let (home, _) = home_with_vault("editor_mouse");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit todo\r".to_vec()));
    // Row 2 is the text's first row; columns 1 and 2 are the gutter's
    // `1 `, so `a` is at column 3. A click there, then X: `Xab`. A drag
    // from column 4 (`a`) to 5 (`b`) selects `a`; Y replaces it: `XYb`.
    let mut keys = b"ab\r\x1b[<0;3;2M\x1b[<0;3;2mX".to_vec();
    keys.extend_from_slice(b"\x1b[<0;4;2M\x1b[<32;5;2M\x1b[<0;5;2mY");
    // To the line's end, ` old` and a line `gone`: a double click on
    // `old` (column 8) and `new` replaces it; a triple click on `gone`
    // (row 3) and `kept` replaces that line.
    keys.extend_from_slice(b"\x1b[F old\rgone");
    keys.extend_from_slice(&b"\x1b[<0;8;2M\x1b[<0;8;2m".repeat(2));
    keys.extend_from_slice(b"new");
    keys.extend_from_slice(&b"\x1b[<0;3;3M\x1b[<0;3;3m".repeat(3));
    keys.extend_from_slice(b"kept\x13");
    steps.push(("Ctrl+S save", keys));
    // "Not saved: demo notes ... are never saved."
    steps.push(("never", b"\x05".to_vec()));
    steps.push(("preview", b"\x05".to_vec()));
    // Ctrl+Q cannot save a demo note; Ctrl+Q again closes.
    steps.push(("Ctrl+S save", b"\x11".to_vec()));
    steps.push(("again", b"\x11".to_vec()));
    steps.push((SHELL_READY, b"lock\r".to_vec()));
    steps.push((LOCKED, format!("{}\r", code(&home)).into_bytes()));
    // Demo notes are never saved: after unlocking again, the text typed
    // is nowhere.
    steps.push(("unlocked.", b"search --text kept\r".to_vec()));
    steps.push(("found.", b"quit\r".to_vec()));
    let cmd = format!("'{BIN}' unlock --demo-notes-for-test diary");
    let (ok, output) = dialog(&cmd, &home, &steps);
    assert!(ok, "{output}");
    let preview = output.find("preview").unwrap();
    let locked = output.find(LOCKED).unwrap();
    // On in the editor, off for the preview, on again after it.
    let first_on = output.find(ON).expect("reports on in the editor");
    assert!(first_on < preview);
    assert!(
        output[first_on..preview].contains(OFF),
        "off for the preview"
    );
    assert!(output[preview..locked].contains(ON), "on again after it");
    // Off before the lock screen; never on again after it, the viewer
    // included.
    assert!(output[..locked].rfind(OFF) > output[..locked].rfind(ON));
    assert!(!output[locked..].contains(ON), "on after the lock");
    // The edited text, on the screen as the preview showed it: its cells
    // matched the editor's, so the frame writer sent none of them again.
    let rows = replay(&output[..preview]);
    assert!(rows.iter().any(|r| r.contains("XYb new")), "{rows:?}");
    assert!(rows.iter().any(|r| r.contains("kept")), "{rows:?}");
    assert!(
        !rows.iter().any(|r| r.contains("old") || r.contains("gone")),
        "{rows:?}"
    );
}

/// The screen `output` leaves, row by row: cursor moves (`ESC [ row ; col
/// H`) and printed characters onto a grid, `ESC [ 2 J` clears it, and
/// every other sequence is skipped. Enough for Crystal's frame writer,
/// which writes each changed cell after an absolute move.
fn replay(output: &str) -> Vec<String> {
    let mut rows: Vec<Vec<char>> = Vec::new();
    let (mut row, mut col) = (0usize, 0usize);
    let mut chars = output.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                Some('[') => {
                    let mut params = String::new();
                    for c in chars.by_ref() {
                        if c.is_ascii_alphabetic() || c == '~' {
                            match c {
                                'H' => {
                                    let mut at = params.split(';').map(|n| n.parse().unwrap_or(1));
                                    row = at.next().unwrap_or(1).max(1) - 1;
                                    col = at.next().unwrap_or(1).max(1) - 1;
                                }
                                'J' if params == "2" => rows.clear(),
                                _ => {}
                            }
                            break;
                        }
                        params.push(c);
                    }
                }
                // OSC: up to BEL or ESC backslash.
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' => col = 0,
            '\n' => row += 1,
            c if c.is_control() => {}
            c => {
                if rows.len() <= row {
                    rows.resize(row + 1, Vec::new());
                }
                let line = &mut rows[row];
                if line.len() <= col {
                    line.resize(col + 1, ' ');
                }
                line[col] = c;
                col += 1;
            }
        }
    }
    rows.into_iter().map(|r| r.into_iter().collect()).collect()
}

/// Link suggestions in the editor (roadmap W1 to W6): `[[` and a few
/// letters, Enter links the first match; `[[`, the list shows both notes,
/// a click on its second row links that one. Saved, both links resolve.
#[test]
fn link_suggestions_complete_links_by_key_and_click() {
    let (home, _) = home_with_vault("editor_suggest");
    // One session per note, each its own fresh shell.
    for name in ["garden", "plan"] {
        let mut steps = pass_step(&code(&home));
        steps.push((SHELL_READY, format!("edit {name}\r").into_bytes()));
        steps.push(("confirm", b"\r".to_vec()));
        steps.push(("Ctrl+S save", format!("# {name}\x13\x11").into_bytes()));
        steps.push((SHELL_READY, b"quit\r".to_vec()));
        let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
        assert!(ok, "{output}");
    }
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit today\r".to_vec()));
    steps.push(("confirm", b"\r".to_vec()));
    // `[[ga` and Enter: `[[garden]]`. Then ` and [[`: the text is
    // `1 see [[garden]] and [[]]` on row 2, the cursor after `[[` at
    // column 23 (1-based); the list opens below it, `garden` on row 3,
    // `plan` on row 4. Once it shows (only the list shows `plan`), a
    // press and release on `plan`, then Ctrl+S. Waits are single words:
    // the frame skips cells already blank.
    steps.push(("Ctrl+S save", b"see [[ga\r and [[".to_vec()));
    steps.push(("plan", b"\x1b[<0;24;4M\x1b[<0;24;4m\x13".to_vec()));
    steps.push(("Saved.", b"\x11".to_vec()));
    steps.push((SHELL_READY, b"links\r".to_vec()));
    steps.push(("broken", b"edit today\r".to_vec()));
    steps.push(("Ctrl+S save", b"\x05".to_vec()));
    // The viewer's key line; its text is drawn over the shell's, so only
    // the changed cells, and `see` can come in pieces.
    steps.push(("follow", b"q".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
    // The viewer's frame comes after the answer to `links`.
    let viewed = visible(&output[output.find("broken").unwrap()..]);
    assert!(viewed.contains("garden and plan"), "{viewed:?}");
}

/// The block menu (decision 0085): a right click on `intro` opens it,
/// → Down Enter inserts an H2 below; a second right click there, the
/// mouse over Callout and a click on Warning insert a callout; a right
/// click in the callout opens nothing, so the `j` after it is typed.
/// Viewed, the note shows the callout, then the heading.
#[test]
fn the_block_menu_inserts_blocks() {
    let (home, _) = home_with_vault("block_menu");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit today\r".to_vec()));
    steps.push(("confirm", b"\r".to_vec()));
    // `  intro` on row 2 (1-based), from column 3. The menu's main box
    // opens at the click (column 5), Heading ▸ on its first row.
    steps.push(("Ctrl+S save", b"intro\x1b[<2;5;2M".to_vec()));
    steps.push(("Heading", b"\x1b[C\x1b[B\rTitle".to_vec()));
    // Again on `intro`: Callout is the main box's fourth row (row 5); its
    // submenu right of the box (columns 19 to 30), Warning its eighth
    // row (row 12).
    steps.push(("Title", b"\x1b[<2;5;2M".to_vec()));
    steps.push(("Callout", b"\x1b[<35;6;5M".to_vec()));
    steps.push(("Warning", b"\x1b[<0;22;12M\x1b[<0;22;12mcareful".to_vec()));
    // `intro`, a blank row, the callout's title and body (row 5): a right
    // click there opens nothing.
    steps.push(("careful", b"\x1b[<2;8;5Mj\x13".to_vec()));
    steps.push(("Saved.", b"\x11".to_vec()));
    steps.push((SHELL_READY, b"edit today\r".to_vec()));
    steps.push(("Ctrl+S save", b"\x05".to_vec()));
    steps.push(("q shell", b"q".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let cmd = format!("stty rows 24 cols 80; exec '{BIN}' unlock diary");
    let (ok, output) = dialog(&cmd, &home, &steps);
    assert!(ok, "{output}");
    // The viewer's frame, after the save (the shell's line `edit today`
    // is drawn again only after it).
    let viewed = visible(&output[output.rfind("Saved.").unwrap()..]);
    let at = |word: &str| {
        viewed
            .find(word)
            .unwrap_or_else(|| panic!("{word}: {viewed:?}"))
    };
    // Words come in pieces: `int` of `intro`.
    assert!(at("int") < at("Warning"), "{viewed:?}");
    assert!(at("Warning") < at("carefulj"), "{viewed:?}");
    assert!(at("carefulj") < at("Title"), "{viewed:?}");
}

/// Live tables (steps TF1 to TF11): the menu's grid inserts a 3 × 2
/// table by hover and click; a click on the last padding column of a
/// cell (it went one cell right) types in that cell; Enter moves down a
/// row, and in the last row adds one; a typed `|` is saved as `\|`.
/// `search` shows each saved line as written.
#[test]
fn live_tables_pick_click_and_guard() {
    let (home, _) = home_with_vault("live_tables");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit today\r".to_vec()));
    steps.push(("confirm", b"\r".to_vec()));
    // `intro` on row 2 from column 3; the menu's main box at column 5,
    // Table its third row (row 4); the grid right of the box (from
    // column 19), level with Table: cell (3, 2) at column 24, row 5.
    steps.push(("Ctrl+S save", b"intro\x1b[<2;5;2M".to_vec()));
    steps.push(("Heading", b"\x1b[<35;6;4M".to_vec()));
    steps.push(("Pick", b"\x1b[<35;24;5M".to_vec()));
    steps.push(("×", b"\x1b[<0;24;5M\x1b[<0;24;5mAlpha".to_vec()));
    // The table from row 4: its top border, the header (row 5), the
    // `|---|` line's border, the first body row (row 7). The first
    // column is `│ Alpha │` from column 3: its last padding column is 10.
    steps.push((
        "Alpha",
        b"\x1b[<0;10;7M\x1b[<0;10;7mZed1\rYak1\r|q1\x13".to_vec(),
    ));
    steps.push(("Saved.", b"\x11".to_vec()));
    // `search` shows 3 lines a note: the three typed ones hold a `1`.
    steps.push((SHELL_READY, b"search --text 1\r".to_vec()));
    steps.push(("markdown", b"quit\r".to_vec()));
    let cmd = format!("stty rows 24 cols 80; exec '{BIN}' unlock diary");
    let (ok, output) = dialog(&cmd, &home, &steps);
    assert!(ok, "{output}");
    let found = visible(&output[output.find("search --text 1").unwrap()..]);
    // Each in the first column: the row starts with it.
    for line in ["| Zed1", "| Yak1", "| \\|q1"] {
        assert!(found.contains(line), "{line}: {found:?}");
    }
}

/// Creates the Markdown note `name` holding `body`, one session.
fn create_note(home: &Path, name: &str, body: &str) {
    let mut steps = pass_step(&code(home));
    steps.push((SHELL_READY, format!("edit {name}\r").into_bytes()));
    steps.push(("confirm", b"\r".to_vec()));
    steps.push(("Ctrl+S save", format!("{body}\x13\x11").into_bytes()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), home, &steps);
    assert!(ok, "{output}");
}

/// Live mode follows links as the viewer does (step LF3): with unsaved
/// changes a click on `[[plan#Checks]]` asks to save first; saved, it
/// opens `plan` live. Motion reports are on in the live editor and off
/// again in the shell.
#[test]
fn live_editor_follows_links() {
    let (home, _) = home_with_vault("live_links");
    create_note(&home, "plan", "# Plan\r\r## Checks\r\rlast");
    create_note(&home, "today", "see [[plan#Checks");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit today\r".to_vec()));
    // `  xsee plan#Checks` on row 2: the link from column 8 (1-based).
    // The editor's key line: "live" is in the command's echo too.
    steps.push(("Ctrl+S save", b"x".to_vec()));
    steps.push(("[+]", b"\x1b[<0;10;2M\x1b[<0;10;2m".to_vec()));
    // One word: the frame writer draws words one by one.
    steps.push(("Unsaved", b"\x11\x11".to_vec()));
    // Saved as it was: `  see plan#Checks`, the link from column 7.
    steps.push((SHELL_READY, b"edit today\r".to_vec()));
    steps.push(("Ctrl+S save", b"\x1b[<0;8;2M\x1b[<0;8;2m".to_vec()));
    steps.push(("last", b"\x11".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
    assert!(
        output.contains("\x1b[?1003h"),
        "motion reports in live mode"
    );
    assert!(output.rfind("\x1b[?1003l").unwrap() > output.rfind("\x1b[?1003h").unwrap());
}

/// The mouse in the viewer (decision 0076): a click on `[[plan#Checks]]`
/// opens `plan` at that heading, a click on the heading's `>` folds it
/// (` …`), Backspace goes back. The viewer turns every-motion reports on;
/// back in the shell they are off again.
#[test]
fn viewer_clicks_follow_links_and_fold() {
    let (home, _) = home_with_vault("viewer_mouse");
    create_note(&home, "plan", "# Plan\r\r## Checks\r\rlast");
    // Ctrl+S closes the link suggestions over `[[plan#Checks]]` and saves.
    create_note(&home, "today", "see [[plan#Checks");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit today\r".to_vec()));
    steps.push(("Ctrl+S save", b"\x05".to_vec()));
    // `  see plan#Checks` on row 2: the link from column 7 (1-based).
    steps.push(("q shell", b"\x1b[<0;8;2M\x1b[<0;8;2m".to_vec()));
    // `plan`: `◉ Plan` on row 2, `○ Checks` on row 4; its `>` in column 1.
    steps.push(("Plan", b"\x1b[<0;1;4M\x1b[<0;1;4m".to_vec()));
    steps.push(("…", b"\x7f".to_vec()));
    steps.push(("see", b"q".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
    let on = output
        .find("\x1b[?1003h")
        .expect("motion reports on in the viewer");
    assert!(output.rfind("\x1b[?1003l").unwrap() > output.rfind("\x1b[?1003h").unwrap());
    // On with the viewer's first frame, before its key line.
    assert!(on < output.find("q shell").unwrap());
}

/// The mouse moving with no button held is not activity (decision 0076):
/// with auto-lock after 3 seconds, the viewer open and a motion report
/// every second for 5 seconds, the lock comes anyway, so the `q` sent
/// after them lands on the lock screen, never back in the shell. If
/// moving counted, `q` would close the viewer first.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses a debug-only test hook")]
fn moving_the_mouse_does_not_hold_off_auto_lock() {
    let (home, _) = home_with_vault("auto_lock_motion");
    create_note(&home, "x", "text");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit x\r".to_vec()));
    steps.push(("Ctrl+S save", b"\x05".to_vec()));
    steps.push(("q shell", Vec::new()));
    for _ in 0..5 {
        steps.push(("", PAUSE_ONE_SECOND.to_vec()));
        steps.push(("", b"\x1b[<35;5;5M".to_vec()));
    }
    steps.push(("", b"q".to_vec()));
    steps.push((
        "5 minutes idle; notes and history were wiped",
        b"\x1b".to_vec(),
    ));
    let cmd = format!("'{BIN}' unlock --lock-after-for-test 3 diary");
    let (ok, output) = dialog(&cmd, &home, &steps);
    assert!(ok, "{output}");
    let viewer = output.find("q shell").unwrap();
    let locked = output.find("5 minutes idle").unwrap();
    assert!(
        !output[viewer..locked].contains(SHELL_READY),
        "back in the shell before the lock: {output}"
    );
    // Motion reports off before the lock screen.
    let before = &output[..locked];
    assert!(before.rfind("\x1b[?1003l").unwrap() > before.rfind("\x1b[?1003h").unwrap());
}

/// A heading chosen by a click (roadmap J7): `[[plan#` lists `plan`'s
/// headings, the key line names the list, a click on the second row
/// links `[[plan#Checks]]`; unlocked again, `links` finds it.
#[test]
fn a_click_links_a_heading() {
    let (home, _) = home_with_vault("editor_heading_click");
    create_note(&home, "plan", "# Plan\r\r## Checks");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit today\r".to_vec()));
    steps.push(("confirm", b"\r".to_vec()));
    // `1 see [[plan#]]`, the cursor after `#` at column 14 (1-based) on
    // row 2; the list below it, `# Plan` on row 3, `# Checks` on row 4.
    steps.push(("Ctrl+S save", b"see [[plan#".to_vec()));
    // `Heading`: the frame skips the `s` the key line had there.
    steps.push(("Heading", b"\x1b[<0;15;4M\x1b[<0;15;4m\x13".to_vec()));
    steps.push(("Saved.", b"\x11".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
    // The second row, not the first: `Checks` written before `]]`.
    let after = visible(&output[output.find("Heading").unwrap()..]);
    assert!(after.contains("Checks]]"), "{after:?}");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"links\r".to_vec()));
    steps.push(("No broken links.", b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
}

/// A block without an id in another note (roadmap J6, decision 0075):
/// choosing it saves a new `^id` into that note first, then writes the
/// link. With vault.age replaced on disk before the choice, that save is
/// refused and nothing is written; otherwise, unlocked again, `links`
/// finds the link's id in the other note. (The frame skips cells the
/// shell under it drew the same, so the screen is not read back.)
#[test]
fn a_block_in_another_note_gets_its_id_saved_first() {
    let (home, vault) = home_with_vault("editor_block_id");
    create_note(&home, "plan", "First para");
    // `[[plan#^`: the list shows `First para`. Synced, then Enter.
    let typed = |sync: bool| {
        let mut steps = pass_step(&code(&home));
        steps.push((SHELL_READY, b"edit today\r".to_vec()));
        steps.push(("confirm", b"\r".to_vec()));
        steps.push(("Ctrl+S save", b"see [[plan#^".to_vec()));
        if sync {
            steps.push(("First", SYNC_DIARY.to_vec()));
            steps.push(("", b"\r".to_vec()));
        } else {
            steps.push(("First", b"\r".to_vec()));
        }
        steps
    };
    let before = std::fs::read(vault.join("vault.age")).unwrap();
    let mut steps = typed(true);
    // Not saved, so the new note is discarded: Ctrl+Q twice.
    steps.push(("changed", b"\x11\x11".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
    assert!(output.contains("changed on disk"), "the shell says why");
    assert_eq!(std::fs::read(vault.join("vault.age")).unwrap(), before);

    let mut steps = typed(false);
    steps.push(("Linked", b"\x13".to_vec()));
    steps.push(("Saved.", b"\x11".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
    // Unlocked again: `today`'s `[[plan#^id]]` finds that id in `plan`,
    // so both saves are on disk (an id missing there is a broken link).
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"links\r".to_vec()));
    steps.push(("No broken links.", b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
}

/// Choosing a block without an id in another demo note saves nothing:
/// vault.age stays byte for byte the same.
#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "uses the debug-only --demo-notes-for-test"
)]
fn demo_notes_get_no_new_block_id() {
    let (home, vault) = home_with_vault("editor_demo_block");
    let before = std::fs::read(vault.join("vault.age")).unwrap();
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit guide\r".to_vec()));
    steps.push(("Ctrl+S save", b"[[welcome#^secret".to_vec()));
    steps.push(("secret-demo", b"\r".to_vec()));
    steps.push(("Not linked", b"\x11\x11".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(
        &format!("'{BIN}' unlock --demo-notes-for-test diary"),
        &home,
        &steps,
    );
    assert!(ok, "{output}");
    assert_eq!(std::fs::read(vault.join("vault.age")).unwrap(), before);
}

/// A session with the debug-only demo notes never saves: vault.age stays
/// byte for byte the same.
#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "uses the debug-only --demo-notes-for-test"
)]
fn demo_notes_are_never_saved() {
    let (home, vault) = home_with_vault("editor_demo");
    let before = std::fs::read(vault.join("vault.age")).unwrap();
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit welcome\r".to_vec()));
    steps.push(("Ctrl+S save", b"x\x13".to_vec()));
    steps.push(("never saved", b"\x11\x11".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(
        &format!("'{BIN}' unlock --demo-notes-for-test diary"),
        &home,
        &steps,
    );
    assert!(ok, "{output}");
    assert_eq!(std::fs::read(vault.join("vault.age")).unwrap(), before);
}

// ---- Phase 4 acceptance: kill -9 during a save never corrupts the vault ----

/// Unlocks the vault, opens `edit n`, types 300 characters each followed
/// by Ctrl+S (300 saves in a row), and kills Crystal with SIGKILL
/// `delay_ms` after the burst was sent.
fn kill_during_saves(home: &Path, delay_ms: u64) {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    // The shell prints its own pid, then becomes Crystal (`exec` keeps the
    // pid): the line always comes before Crystal's prompt. With Crystal as
    // a background job printing `$!`, the prompt could come first, and the
    // wait for it, which starts after the pid line, never ended.
    let cmd = format!("echo; echo crystal-pid=$$; exec '{BIN}' unlock diary");
    let mut child = Command::new("script")
        .args(["-qec", &cmd, "/dev/null"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .env("HOME", home)
        .current_dir(home)
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n @ 1..) = stdout.read(&mut buf) {
            if tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut output = Vec::new();
    let mut seen = 0;
    let mut wait_for = |marker: &str, output: &mut Vec<u8>| {
        loop {
            if let Some(at) = output[seen..]
                .windows(marker.len())
                .position(|w| w == marker.as_bytes())
            {
                seen += at + marker.len();
                return;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left) {
                Ok(chunk) => output.extend(chunk),
                Err(_) => panic!("no {marker:?}: {:?}", text(output)),
            }
        }
    };
    wait_for("crystal-pid=", &mut output);
    wait_for("\n", &mut output);
    let line = text(&output);
    let pid: String = line[line.rfind("crystal-pid=").unwrap() + 12..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    wait_for(PROMPT, &mut output);
    stdin
        .write_all(format!("{}\r", code(home)).as_bytes())
        .unwrap();
    wait_for(SHELL_READY, &mut output);
    stdin.write_all(b"edit n\r").unwrap();
    wait_for("Ctrl+S save", &mut output);
    stdin.write_all(&b"x\x13".repeat(300)).unwrap();
    stdin.flush().unwrap();
    std::thread::sleep(Duration::from_millis(delay_ms));
    let killed = Command::new("kill").args(["-9", &pid]).status().unwrap();
    assert!(killed.success(), "kill -9 {pid}");
    drop(stdin);
    let _ = child.wait();
}

/// The vault's generation counter, as stored in the state directory.
fn counter(home: &Path) -> u64 {
    let text = std::fs::read_to_string(vault_counter(home, "diary")).unwrap();
    text.trim_end().parse().unwrap()
}

/// Phase 4 acceptance: Crystal is killed with SIGKILL while saving, at a
/// different moment each round. Every time, the vault opens again without
/// a rollback warning (the counter is never ahead of the file), and only
/// Crystal's own files and atomic-writer leftovers are in the directory.
///
/// At least one kill must land mid-write, between the atomic writer's
/// temp file and its rename: the rounds go on until one leaves a temp file
/// behind (each write sweeps older ones, and the test removes them before
/// each round, so a temp file after a kill is that round's).
#[test]
fn kill_9_during_saves_never_corrupts_the_vault() {
    const MIN_ROUNDS: u64 = 12;
    const MAX_ROUNDS: u64 = 60;
    let (home, vault) = home_with_vault("kill_during_saves");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit n\r".to_vec()));
    steps.push(("confirm", b"\r".to_vec()));
    steps.push(("Ctrl+S save", b"start\x13".to_vec()));
    steps.push(("Saved.", b"\x11".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
    let first = counter(&home);
    let is_temp = |file: &str| file.starts_with(".vault.age.tmp-");

    let mut mid_write = 0;
    let mut round = 0;
    while round < MIN_ROUNDS || (mid_write == 0 && round < MAX_ROUNDS) {
        for file in vault_files(&vault).into_iter().filter(|f| is_temp(f)) {
            std::fs::remove_file(vault.join(file)).unwrap();
        }
        // 0 to 330 ms after the burst: before, during and after saves.
        kill_during_saves(&home, (round % 12) * 30);
        let files = vault_files(&vault);
        for file in &files {
            let known = ["VERSION", "identity.age", "vault.age"];
            assert!(
                known.contains(&file.as_str()) || is_temp(file),
                "round {round}: unexpected {file}"
            );
        }
        if files.iter().any(|f| is_temp(f)) {
            mid_write += 1;
        }
        // Opens at once: no damage, and no rollback (a counter ahead of
        // the file would stop at the `restore` question instead).
        let steps = vec![
            (PROMPT, format!("{}\r", code(&home)).into_bytes()),
            (SHELL_READY, b"quit\r".to_vec()),
        ];
        let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
        assert!(ok, "round {round}: {output}");
        assert!(!output.contains("restore"), "round {round}: {output}");
        round += 1;
    }
    assert!(
        mid_write > 0,
        "no kill in {round} rounds landed between a temp file and its rename"
    );
    // Saves ran in the rounds, not only before them.
    assert!(
        counter(&home) > first + MIN_ROUNDS,
        "too few saves happened: {} after {first}",
        counter(&home)
    );
}

// ---- Phase 4 acceptance: strace shows only ciphertext writes inside the vault ----

/// Whether strace can trace a child here. secureblue's SELinux boolean
/// `deny_ptrace` blocks it (docs/guide/setup.md, "ptrace and SELinux
/// deny_ptrace"); GitHub's runners allow it, and CI installs strace.
fn strace_works() -> bool {
    std::process::Command::new("strace")
        .args(["-f", "-o", "/dev/null", "true"])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// `-xx` prints every byte as `\xHH`; this undoes it.
fn unhex(quoted: &str) -> Vec<u8> {
    quoted
        .split("\\x")
        .skip(1)
        .map(|h| u8::from_str_radix(&h[..2], 16).unwrap())
        .collect()
}

/// The path `strace -yy` printed for the first fd argument, `name(N</path>`.
/// `-xx` prints the path as `\xHH` too, so it holds no `<` or `>` of its
/// own; a device adds its numbers after it (`3</dev/tty<char 5:0>>`).
fn fd_path(call: &str) -> Option<String> {
    let start = call.find('<')? + 1;
    let end = start + call[start..].find(['<', '>'])?;
    String::from_utf8(unhex(&call[start..end])).ok()
}

/// Like `fd_path`, but a missing path fails the test: strace prints the
/// bare fd number when it cannot read `/proc/PID/fd`, and a check that
/// skipped such calls would pass without checking anything.
fn traced_path(call: &str, part: &str) -> String {
    fd_path(part).unwrap_or_else(|| {
        panic!(
            "strace printed no path for an fd ({call}): Crystal is non-dumpable, so its \
             /proc/PID/fd is root's, mode 0500; strace needs CAP_DAC_READ_SEARCH to read it, \
             as CI gives it"
        )
    })
}

/// The quoted string arguments of a call, decoded from `-xx`'s `\xHH`
/// (which also turns `"` into `\x22`, so a quote only ever delimits).
fn quoted(call: &str) -> Vec<Vec<u8>> {
    call.split('"').skip(1).step_by(2).map(unhex).collect()
}

/// A note title only the strace test types, to look for on disk.
const TITLE_CANARY: &str = "title-canary-5e1d0b";

/// Every syscall that can write, create, rename or remove a file. strace
/// traces them all; Crystal may use only some, and only as checked below.
const WRITE_FAMILY: &str = "open,openat,creat,write,writev,pwrite64,pwritev,pwritev2,\
                            sendfile,copy_file_range,splice,rename,renameat,renameat2,\
                            unlink,unlinkat,link,linkat,symlink,symlinkat,mkdir,mkdirat,\
                            truncate,ftruncate,fallocate";

/// Phase 4 acceptance: with every write-family syscall of a `new`, type,
/// Ctrl+S session traced, Crystal writes inside the vault directory only
/// the atomic writer's temp files, holding an age file and never the
/// note's title or text; in the state directory only the counter's temp
/// file, holding a number; and otherwise only to its terminal (/dev/pts).
/// Each file's bytes are checked whole, so text split across two writes
/// is still found.
///
/// Crystal is non-dumpable, so strace sees its written bytes only with
/// CAP_SYS_PTRACE (without it, it shows addresses) and its fd paths only
/// with CAP_DAC_READ_SEARCH (without it, bare fd numbers). The test
/// therefore runs in CI only, which gives strace both capabilities and
/// runs it with `--ignored`.
#[test]
#[ignore = "CI only: needs strace with CAP_SYS_PTRACE and CAP_DAC_READ_SEARCH (see .github/workflows/ci.yml)"]
fn strace_shows_only_ciphertext_written() {
    use std::collections::BTreeMap;

    assert!(
        strace_works(),
        "strace cannot trace here (not installed, or ptrace denied): this test runs in CI"
    );
    let (home, vault) = home_with_vault("strace");
    let state = state_dir(&home);
    let trace = home.join("trace.txt");
    let cmd = format!(
        "strace -f -qq -yy -xx -s 100000000 -e trace={WRITE_FAMILY} -o '{}' '{BIN}' unlock diary",
        trace.display()
    );
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, format!("edit {TITLE_CANARY}\r").into_bytes()));
    steps.push(("confirm", b"\r".to_vec()));
    steps.push(("Ctrl+S save", format!("{CANARY}\x13").into_bytes()));
    steps.push(("Saved.", b"\x11".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&cmd, &home, &steps);
    assert!(ok, "{output}");

    let vault = vault.to_str().unwrap();
    let state = state.to_str().unwrap();
    let temp_in = |path: &str, dir: &str, name: &str| {
        path.strip_prefix(dir)
            .and_then(|rest| rest.strip_prefix("/."))
            .is_some_and(|file| file.starts_with(name) && file[name.len()..].starts_with(".tmp-"))
    };
    // Crystal opens /dev/tty (startup step 5); the pty behind it is /dev/pts.
    let terminal = |path: &str| path == "/dev/tty" || path.starts_with("/dev/pts/");
    // What was written to each file, in order.
    let mut written: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let log = std::fs::read_to_string(&trace).unwrap();
    for line in log.lines() {
        // `-f` puts the pid first.
        let call = line
            .split_once(' ')
            .map_or(line, |(_, call)| call.trim_start());
        // Signals (`---`), exits (`+++`) and anything not a call.
        let Some((name, _)) = call.split_once('(') else {
            continue;
        };
        if !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        {
            continue;
        }
        match name {
            "open" | "openat" => {
                let writes = ["O_WRONLY", "O_RDWR", "O_CREAT", "O_TRUNC", "O_APPEND"];
                if !writes.iter().any(|flag| call.contains(flag)) {
                    continue;
                }
                let Some((_, result)) = call.rsplit_once(" = ") else {
                    continue;
                };
                if result.starts_with('-') {
                    continue; // failed open
                }
                let path = traced_path(call, result);
                let path = path.as_str();
                assert!(
                    terminal(path)
                        || temp_in(path, vault, "vault.age")
                        || temp_in(path, vault, "VERSION")
                        || (path.starts_with(state) && path.contains(".gen.tmp-")),
                    "opened for writing: {call}"
                );
            }
            "write" | "writev" | "pwrite64" | "pwritev" | "pwritev2" => {
                let path = traced_path(call, call);
                if terminal(&path) {
                    continue;
                }
                assert_eq!(name, "write", "only write() reaches a file: {call}");
                // Without CAP_SYS_PTRACE, strace cannot read a non-dumpable
                // process and prints an address instead of the bytes.
                let Some(quote) = call.find('"') else {
                    panic!(
                        "strace could not read what Crystal wrote ({call}): it needs \
                         CAP_SYS_PTRACE, as CI gives it"
                    );
                };
                written
                    .entry(path)
                    .or_default()
                    .extend(unhex(&call[quote..]));
            }
            // A temp file onto its target, in the same directory: VERSION
            // and vault.age in the vault, a counter in the state directory.
            "renameat2" => {
                let dir = traced_path(call, call);
                let [from, to] = &quoted(call)[..] else {
                    panic!("renamed: {call}");
                };
                let to = String::from_utf8_lossy(to);
                let allowed = if dir == vault {
                    to == "vault.age" || to == "VERSION"
                } else {
                    dir == state && to.ends_with(".gen")
                };
                assert!(
                    allowed && from.starts_with(format!(".{to}.tmp-").as_bytes()),
                    "renamed: {call}"
                );
            }
            "unlinkat" => {
                let names = quoted(call);
                assert!(
                    names.len() == 1 && names[0].windows(5).any(|w| w == b".tmp-"),
                    "deleted: {call}"
                );
            }
            // The state directory's walk: each level exists already.
            "mkdirat" => assert!(call.contains("= -1 EEXIST"), "created: {call}"),
            _ => panic!("unexpected write-family call: {call}"),
        }
    }

    let mut vault_files = 0;
    for (path, data) in &written {
        for canary in [CANARY, TITLE_CANARY] {
            assert!(
                !data.windows(canary.len()).any(|w| w == canary.as_bytes()),
                "note content ({canary}) written to {path}"
            );
        }
        if temp_in(path, vault, "vault.age") {
            vault_files += 1;
            assert!(
                data.starts_with(b"age-encryption.org/v1\n"),
                "not an age file: {path}"
            );
        } else if path.starts_with(state) {
            assert!(
                data.iter().all(|b| b.is_ascii_digit() || *b == b'\n'),
                "not a counter: {path}"
            );
        } else {
            assert!(temp_in(path, vault, "VERSION"), "written: {path}");
            assert_eq!(data, b"2\n");
        }
    }
    assert!(vault_files >= 1, "no save was traced: {log}");
}

// ---- mv and rm (decision 0033) ----

/// `mv` renames a note and rewrites the links to it in the same save; `rm`
/// deletes only after Yes is chosen (No is selected first). Both hold
/// after a fresh unlock.
#[test]
fn mv_rewrites_links_and_rm_asks_first() {
    let (home, _) = home_with_vault("mv_rm");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit plan\r".to_vec()));
    steps.push(("confirm", b"\r".to_vec()));
    steps.push(("Ctrl+S save", b"# Plan\x13".to_vec()));
    // Closing the editor draws the shell again; "confirm" is only on the
    // question's key line, so the wait below is the second note's question.
    steps.push(("Saved.", b"\x11".to_vec()));
    steps.push((SHELL_READY, b"edit index\r".to_vec()));
    steps.push(("confirm", b"\r".to_vec()));
    steps.push(("Ctrl+S save", b"See [[plan|the plan]].\x13\x11".to_vec()));
    steps.push((SHELL_READY, b"mv plan work/goals\r".to_vec()));
    steps.push(("Moved.", b"rm index\r".to_vec()));
    // Waits on one word: the frame writer skips cells that did not
    // change, so a line may arrive in pieces. The answer is typed after
    // the question showed (a typed-ahead one is dropped, see
    // rm_ignores_a_typed_ahead_answer): Enter keeps No. The next unlock
    // checks the result.
    steps.push(("confirm", b"\r".to_vec()));
    steps.push(("", b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");

    // The link followed the note (n selects it, Enter follows it to
    // work/goals); then index is deleted for good.
    let mut steps = pass_step(&code(&home));
    steps.push(("unlocked.", b"edit index\r".to_vec()));
    steps.push(("Ctrl+S save", b"\x05".to_vec()));
    steps.push(("q shell", b"n\r".to_vec()));
    steps.push(("work/goals", b"q".to_vec()));
    steps.push((SHELL_READY, b"rm index\r".to_vec()));
    // 1 selects Yes, Enter confirms.
    steps.push(("confirm", b"1\r".to_vec()));
    steps.push(("", b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");

    let mut steps = pass_step(&code(&home));
    steps.push(("unlocked.", b"rm index\r".to_vec()));
    steps.push(("No note with that name", b"edit goals\r".to_vec()));
    steps.push(("Plan", b"\x11".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
}

/// "rm NAME⏎1⏎" arriving in one read (pasted or typed ahead) deletes
/// nothing: the answer must be typed after the question showed. Esc
/// cancels, and Enter alone keeps No.
#[test]
fn rm_ignores_a_typed_ahead_answer() {
    let (home, _) = home_with_vault("rm_typed_ahead");
    let mut steps = pass_step(&code(&home));
    steps.push((SHELL_READY, b"edit plan\r".to_vec()));
    steps.push(("confirm", b"\r".to_vec()));
    steps.push(("Ctrl+S save", b"# Plan\x13\x11".to_vec()));
    // One write, so one read: the `1⏎` is dropped with the rest of it,
    // and the question waits.
    steps.push((SHELL_READY, b"rm plan\r1\r".to_vec()));
    steps.push(("confirm", b"\x1b".to_vec()));
    steps.push(("deleted.", b"edit plan\r".to_vec()));
    steps.push(("Plan", b"\x11".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
    let shown = visible(&output);
    assert!(shown.contains("Not deleted."), "{shown}");
    assert!(!shown.contains("Deleted."), "{shown}");

    // Enter alone keeps No, selected first; Down and Up move.
    let mut steps = pass_step(&code(&home));
    steps.push(("unlocked.", b"rm plan\r".to_vec()));
    steps.push(("confirm", b"\x1b[B\x1b[A\x1b[B\r".to_vec()));
    steps.push(("deleted.", b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
    let shown = visible(&output);
    assert!(shown.contains("Not deleted."), "{shown}");
    assert!(!shown.contains("Deleted."), "{shown}");

    // Still there after a fresh unlock.
    let mut steps = pass_step(&code(&home));
    steps.push(("unlocked.", b"edit plan\r".to_vec()));
    steps.push(("Plan", b"\x11".to_vec()));
    steps.push((SHELL_READY, b"quit\r".to_vec()));
    let (ok, output) = dialog(&format!("'{BIN}' unlock diary"), &home, &steps);
    assert!(ok, "{output}");
}
