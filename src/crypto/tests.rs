//! Tests of `crypto` (`super`), in a file of their own so
//! the code file stays short (step AR10).

use proptest::prelude::*;

use super::*;
use crate::age_v1::rage;

#[test]
fn fill_random_fills_and_differs() {
    let (mut a, mut b) = ([0u8; 32], [0u8; 32]);
    fill_random(&mut a).unwrap();
    fill_random(&mut b).unwrap();
    // 2^-256 chance of a false failure for each assertion.
    assert_ne!(a, [0u8; 32]);
    assert_ne!(a, b);
    fill_random(&mut []).unwrap();
}

fn pass(s: &str) -> Passphrase {
    Passphrase::new(Zeroizing::new(s.as_bytes().to_vec())).unwrap()
}

fn text(p: &Passphrase) -> &str {
    std::str::from_utf8(p.as_bytes()).unwrap()
}

// decision 0083: 20 symbols from the alphabet in groups of four.
#[test]
fn generated_code_has_the_shown_form() {
    let code = Passphrase::generate().unwrap();
    let shown = text(&code);
    assert_eq!(shown.len(), CODE_LEN);
    let groups: Vec<&str> = shown.split('-').collect();
    assert_eq!(groups.len(), CODE_SYMBOLS / CODE_GROUP);
    for group in groups {
        assert_eq!(group.len(), CODE_GROUP);
        assert!(group.bytes().all(|b| CROCKFORD.contains(&b)), "{shown}");
    }
    // 2^-100 chance of a false failure.
    assert_ne!(code.as_bytes(), Passphrase::generate().unwrap().as_bytes());
}

// Over many codes every symbol turns up: the low 5 bits reach all 32.
#[test]
fn generated_codes_use_the_whole_alphabet() {
    let mut seen = [false; 32];
    for _ in 0..200 {
        for b in Passphrase::generate().unwrap().as_bytes() {
            if let Some(i) = CROCKFORD.iter().position(|c| c == b) {
                seen[i] = true;
            }
        }
    }
    assert!(seen.iter().all(|&s| s), "{seen:?}");
}

// Only a code as shown can be shown.
#[test]
fn only_a_code_as_shown_is_shown() {
    let code = Passphrase::generate().unwrap();
    assert_eq!(code.shown_code(), Some(code.as_bytes()));
    for typed in [
        "7kqm-3xhv-r9td-2bwn-qf8a",
        "7KQM3XHVR9TD2BWNQF8A1234",
        "7KQM-3XHV-R9TD-2BWN-QF8",
        "7KQM-3XHV-R9TD-2BWN-QF8\x1b",
        "correct horse battery staple",
    ] {
        assert_eq!(pass(typed).shown_code(), None, "{typed}");
    }
}

#[test]
fn normalized_reads_a_code_typed_another_way() {
    let shown = "7KQM-3XHV-R9TD-2BWN-QF8A";
    let typed = |s: &str| pass(s).normalized().map(|p| text(&p).to_owned());
    assert_eq!(typed(shown), None, "already as shown");
    assert_eq!(typed("7kqm-3xhv-r9td-2bwn-qf8a").as_deref(), Some(shown));
    assert_eq!(typed("7KQM3XHVR9TD2BWNQF8A").as_deref(), Some(shown));
    assert_eq!(typed("7kqm 3xhv r9td 2bwn qf8a ").as_deref(), Some(shown));
    assert_eq!(typed("7K-QM3XH-VR9TD2BWNQF8A").as_deref(), Some(shown));
    // O reads as 0, I and L as 1.
    assert_eq!(
        typed("OIL0-0000-0000-0000-0000").as_deref(),
        Some("0110-0000-0000-0000-0000")
    );
    // No code: too few or too many symbols, U, or anything else.
    assert_eq!(typed("7KQM-3XHV-R9TD-2BWN-QF8"), None);
    assert_eq!(typed("7KQM-3XHV-R9TD-2BWN-QF8AB"), None);
    // Each with 20 symbols and not in the shown form, so only the foreign
    // symbol refuses it (found by mutation testing, step AR2).
    assert_eq!(typed("ukqm-3xhv-r9td-2bwn-qf8a"), None);
    assert_eq!(typed("7kq_3xhvr9td2bwnqf8a"), None);
    assert_eq!(typed("correct horse battery staple"), None);
    assert_eq!(typed("ÄKQM-3XHV-R9TD-2BWN-QF8A"), None);
}

proptest! {
    // A generated code, typed in lower case without hyphens, reads
    // back as itself; as shown, it needs no normalizing.
    #[test]
    fn generated_codes_normalize_to_themselves(lower in any::<bool>(), spaced in any::<bool>()) {
        let code = Passphrase::generate().unwrap();
        prop_assert!(code.normalized().is_none());
        let mut typed = text(&code).replace('-', if spaced { " " } else { "" });
        if lower {
            typed = typed.to_lowercase();
        }
        let Some(back) = pass(&typed).normalized() else {
            return Err(TestCaseError::fail(format!("no code: {typed}")));
        };
        prop_assert_eq!(back.as_bytes(), code.as_bytes());
    }
}

fn sealed_to(identity: &VaultIdentity, secret: &[u8]) -> Vec<u8> {
    encrypt_to_recipients(secret, &[identity.recipient()])
        .unwrap()
        .0
}

fn sealed_with(p: &str, secret: &[u8]) -> Vec<u8> {
    encrypt_to_passphrase(secret, &pass(p)).unwrap().0
}

#[test]
fn passphrase_must_be_non_empty_utf8() {
    let new = |b: &[u8]| Passphrase::new(Zeroizing::new(b.to_vec())).is_some();
    assert!(new(b"correct horse"));
    assert!(new("pässwörd".as_bytes()));
    assert!(!new(b""));
    assert!(!new(b"\xff\xfe"));
}

// scrypt memory is 2^(log N + 10) bytes; half the memlock limit may go
// to it.
#[test]
fn scrypt_fits_half_of_locked_memory() {
    const MIB: u64 = 1 << 20;
    assert_eq!(fitting_log_n(Some(256 * MIB)), 17);
    assert_eq!(fitting_log_n(Some(300 * MIB)), 17);
    assert_eq!(fitting_log_n(Some(512 * MIB)), 18, "the floor: 256 MiB");
    assert_eq!(fitting_log_n(Some(4096 * MIB)), 21);
    assert_eq!(fitting_log_n(None), MAX_SCRYPT_LOG_N);
    assert_eq!(fitting_log_n(Some(u64::MAX)), MAX_SCRYPT_LOG_N);
    assert_eq!(fitting_log_n(Some(1024)), 1);
    for log_n in 2..=MAX_SCRYPT_LOG_N {
        let limit = 2u64 << (u32::from(log_n) + 10);
        assert_eq!(fitting_log_n(Some(limit)), log_n, "{log_n}");
        assert_eq!(fitting_log_n(Some(limit - 1)), log_n - 1, "{log_n}");
    }
}

// decision 0027: one fixed factor, the largest the floor holds.
#[test]
fn encryption_factor_fits_the_floor() {
    use crate::harden::MEMLOCK_FLOOR;
    assert_eq!(fitting_log_n(Some(MEMLOCK_FLOOR)), ENCRYPT_LOG_N);
}

// Vaults sealed at log N 18, before the factor rose to 20, open on
// every device at the floor; a passwd moves them to 20.
#[test]
fn older_factor_still_opens_at_the_floor() {
    use crate::harden::MEMLOCK_FLOOR;
    assert!(policy_for(Some(MEMLOCK_FLOOR)).max_decrypt >= 18);
}

// Encryption never depends on the device; decryption takes up to
// 16 times that cost, capped by what fits in half the limit.
#[test]
fn policy_is_fixed_for_encryption_and_capped_for_decryption() {
    const MIB: u64 = 1 << 20;
    let policy = |encrypt, max_decrypt| ScryptPolicy {
        encrypt,
        max_decrypt,
    };
    assert_eq!(policy_for(Some(2048 * MIB)), policy(20, 20), "the floor");
    assert_eq!(policy_for(Some(4096 * MIB)), policy(20, 21));
    assert_eq!(policy_for(Some(8192 * MIB)), policy(20, 22));
    assert_eq!(policy_for(Some(64 << 30)), policy(20, 22));
    assert_eq!(policy_for(None), policy(20, 22), "unlimited");
}

#[test]
fn passphrase_round_trip_and_wrong_passphrase() {
    let file = sealed_with("correct horse", b"secret");
    let plain = decrypt_with_passphrase(&file, &pass("correct horse")).unwrap();
    assert_eq!(&plain[..], b"secret");
    let wrong = decrypt_with_passphrase(&file, &pass("wrong horse"));
    assert_eq!(wrong.unwrap_err(), CryptoError::WrongPassphrase);
}

#[test]
fn recipients_round_trip_and_other_keys_refused() {
    let (a, b, other) = (
        VaultIdentity::generate().unwrap(),
        VaultIdentity::generate().unwrap(),
        VaultIdentity::generate().unwrap(),
    );
    let file = encrypt_to_recipients(b"vault", &[a.recipient(), b.recipient()]).unwrap();
    for id in [&a, &b] {
        assert_eq!(&decrypt_with_identity(&file.0, id).unwrap()[..], b"vault");
    }
    let err = decrypt_with_identity(&file.0, &other).unwrap_err();
    assert_eq!(err, CryptoError::NotForThisKey);
    let none = encrypt_to_recipients(b"vault", &[]).err();
    assert_eq!(none, Some(CryptoError::NoRecipients));
}

// A passphrase file is never opened with a key, nor the other way round.
#[test]
fn passphrase_and_key_files_are_not_interchangeable() {
    let id = VaultIdentity::generate().unwrap();
    let by_pass = sealed_with("pw", b"x");
    let by_key = sealed_to(&id, b"x");
    let err = decrypt_with_identity(&by_pass, &id).unwrap_err();
    assert_eq!(err, CryptoError::NotForThisKey);
    let err = decrypt_with_passphrase(&by_key, &pass("pw")).unwrap_err();
    assert_eq!(err, CryptoError::NotForThisKey);
}

#[test]
fn vault_identity_seal_and_open() {
    let id = VaultIdentity::generate().unwrap();
    let file = id.seal_with_passphrase(&pass("pw")).unwrap();
    let opened = VaultIdentity::open_with_passphrase(&file.0, &pass("pw")).unwrap();
    assert_eq!(opened.recipient().to_string(), id.recipient().to_string());
    let vault = sealed_to(&id, b"notes");
    assert_eq!(
        &decrypt_with_identity(&vault, &opened).unwrap()[..],
        b"notes"
    );

    // identity.backup.age is sealed the same way, with the recovery
    // code as the passphrase; another passphrase does not open it.
    let backup = id.seal_with_passphrase(&pass("RECOVERYCODE")).unwrap();
    let opened = VaultIdentity::open_with_passphrase(&backup.0, &pass("RECOVERYCODE")).unwrap();
    assert_eq!(opened.recipient().to_string(), id.recipient().to_string());
    let err = VaultIdentity::open_with_passphrase(&backup.0, &pass("pw")).err();
    assert_eq!(err, Some(CryptoError::WrongPassphrase));

    // Decrypts, but is not an identity.
    let junk = sealed_with("pw", b"not a key");
    let err = VaultIdentity::open_with_passphrase(&junk, &pass("pw")).err();
    assert_eq!(err, Some(CryptoError::Corrupt));
}

// Every single-bit flip at every byte of a small key-encrypted file,
// and every truncation, is refused.
#[test]
fn key_file_bit_flips_and_truncation_are_refused() {
    let id = VaultIdentity::generate().unwrap();
    let file = sealed_to(&id, b"a short vault");
    for i in 0..file.len() {
        let mut bad = file.clone();
        bad[i] ^= 1 << (i % 8);
        assert!(decrypt_with_identity(&bad, &id).is_err(), "flip at {i}");
    }
    for len in 0..file.len() {
        assert!(
            decrypt_with_identity(&file[..len], &id).is_err(),
            "len {len}"
        );
    }
}

// A two-chunk payload (age chunks are 64 KiB plus a 16-byte tag): flips
// in either chunk and cutting the file at the chunk boundary (a valid
// first chunk alone) are refused.
#[test]
fn multi_chunk_flips_and_truncation_are_refused() {
    const CHUNK: usize = 64 << 10;
    const TAG: usize = 16;
    let id = VaultIdentity::generate().unwrap();
    let file = sealed_to(&id, &vec![7u8; CHUNK + 100]);
    let (_, _, payload) = parts(&file);
    let first_end = payload + 16 + CHUNK + TAG; // 16-byte nonce first
    for i in [payload + 16, first_end - 1, first_end, file.len() - 1] {
        let mut bad = file.clone();
        bad[i] ^= 0x80;
        assert!(decrypt_with_identity(&bad, &id).is_err(), "flip at {i}");
    }
    for len in [first_end, first_end + 1, file.len() - 1] {
        assert!(
            decrypt_with_identity(&file[..len], &id).is_err(),
            "len {len}"
        );
    }
}

/// Byte offsets of the parts of an age file: (stanza body start,
/// "---" MAC line start, payload start).
fn parts(file: &[u8]) -> (usize, usize, usize) {
    let find = |needle: &[u8]| {
        file.windows(needle.len())
            .position(|w| w == needle)
            .unwrap()
    };
    let stanza = find(b"\n-> ") + 1;
    let body = stanza + file[stanza..].iter().position(|b| *b == b'\n').unwrap() + 1;
    let mac = find(b"\n--- ") + 1;
    let payload = mac + file[mac..].iter().position(|b| *b == b'\n').unwrap() + 1;
    (body, mac, payload)
}

// A passphrase file: flips in the version line, the stanza, the MAC,
// the nonce and the payload, and truncation. Each try runs scrypt, so
// this samples positions instead of trying all of them.
#[test]
fn passphrase_file_bit_flips_and_truncation_are_refused() {
    let file = sealed_with("pw", b"identity text");
    let (body, mac, payload) = parts(&file);
    let at = [
        0,
        5,
        body,
        body + 10,
        mac + 4,
        mac + 20,
        payload,
        payload + 16,
        file.len() - 1,
    ];
    for i in at {
        let mut bad = file.clone();
        bad[i] ^= 0x01;
        assert!(
            decrypt_with_passphrase(&bad, &pass("pw")).is_err(),
            "flip at {i}"
        );
    }
    for len in [0, body, mac, payload, payload + 16, file.len() - 1] {
        let err = decrypt_with_passphrase(&file[..len], &pass("pw"));
        assert!(err.is_err(), "len {len}");
    }
}

// age's rule: a scrypt stanza must be the only stanza in the file, so
// a passphrase file can't also be opened by a key (and a key file
// can't gain a passphrase). age refuses such a header while parsing,
// before any key is tried, even for the right key.
#[test]
fn scrypt_mixed_with_another_stanza_is_refused() {
    let id = VaultIdentity::generate().unwrap();
    let by_pass = sealed_with("pw", b"x");
    let by_key = sealed_to(&id, b"x");
    let (_, key_mac, _) = parts(&by_key);
    let key_stanza_start = parts(&by_key).0;
    let line_start = by_key[..key_stanza_start - 1]
        .iter()
        .rposition(|b| *b == b'\n')
        .unwrap()
        + 1;
    let key_stanza = &by_key[line_start..key_mac];
    let (_, mac, _) = parts(&by_pass);
    let mixed = [&by_pass[..mac], key_stanza, &by_pass[mac..]].concat();

    let err = decrypt_with_passphrase(&mixed, &pass("pw")).unwrap_err();
    assert_eq!(err, CryptoError::Corrupt);
    let err = decrypt_with_identity(&mixed, &id).unwrap_err();
    assert_eq!(err, CryptoError::Corrupt);
}

// A planted file with scrypt log N = 40 would take hours; it is refused
// before any scrypt work.
#[test]
fn excessive_scrypt_work_factor_is_refused() {
    let file = sealed_with("pw", b"x");
    let (body, _, _) = parts(&file);
    let line = String::from_utf8(file[..body].to_vec()).unwrap();
    let raised = line.replacen(&format!(" {TEST_SCRYPT_LOG_N}\n"), " 40\n", 1);
    assert_ne!(line, raised);
    let bad = [raised.as_bytes(), &file[body..]].concat();
    let err = decrypt_with_passphrase(&bad, &pass("pw")).unwrap_err();
    assert_eq!(err, CryptoError::WorkFactorTooHigh);
}

#[test]
fn size_limits_are_checked_first() {
    let id = VaultIdentity::generate().unwrap();
    let huge = vec![0u8; MAX_CIPHERTEXT + 1];
    let err = decrypt_with_identity(&huge, &id).unwrap_err();
    assert_eq!(err, CryptoError::TooLarge);
    let err = decrypt_with_passphrase(&huge, &pass("pw")).unwrap_err();
    assert_eq!(err, CryptoError::TooLarge);
    let err = encrypt_to_recipients(&huge[..MAX_PLAINTEXT + 1], &[id.recipient()]).err();
    assert_eq!(err, Some(CryptoError::TooLarge));

    // The largest plaintext fits within MAX_CIPHERTEXT.
    let max = encrypt_to_recipients(&huge[..MAX_PLAINTEXT], &[id.recipient()]).unwrap();
    assert!(max.0.len() <= MAX_CIPHERTEXT);
    assert_eq!(
        decrypt_with_identity(&max.0, &id).unwrap().len(),
        MAX_PLAINTEXT
    );
}

// What Crystal wrote before step C2, through the age crate 0.11.5
// (with its grease stanza): rage:: reads tests/corpus/age-rage/,
// written by that crate before step C3 removed it.

// Decision 0042: existing vaults open unchanged. identity.age,
// identity.backup.age and vault.age as old Crystal wrote them through
// the age crate open here, and give the same key.
#[test]
fn opens_files_written_by_the_age_crate() {
    let identity_age = rage::file("scrypt-identity.age");
    let backup_age = rage::file("scrypt-backup.age");
    // To key0, holding one byte: 0 (the generator's pattern).
    let vault_age = rage::file("x25519-1-1.age");
    let key0 = rage::key_strings()[0].1.clone();

    let id = VaultIdentity::open_with_passphrase(&identity_age, &pass("correct horse")).unwrap();
    assert_eq!(id.recipient().to_string(), key0);
    let from_backup = VaultIdentity::open_with_passphrase(&backup_age, &pass("K7QM3XRD")).unwrap();
    assert_eq!(from_backup.recipient().to_string(), key0);
    assert_eq!(&decrypt_with_identity(&vault_age, &id).unwrap()[..], [0]);

    // Wrong passphrase and wrong key give the same errors as before.
    let err = VaultIdentity::open_with_passphrase(&identity_age, &pass("wrong")).err();
    assert_eq!(err, Some(CryptoError::WrongPassphrase));
    let other = VaultIdentity::generate().unwrap();
    let err = decrypt_with_identity(&vault_age, &other).unwrap_err();
    assert_eq!(err, CryptoError::NotForThisKey);
}

// decision 0027: files written at up to 16 times Crystal's own cost
// (log N + 4, as old age-timed files could be) still open; one more is
// refused before any scrypt work. The age crate wrote both at "pw".
#[test]
fn age_crate_work_factors_up_to_the_cap_open() {
    assert_eq!(TEST_SCRYPT_LOG_N + 4, 14, "the fixtures' work factors");
    let at_cap = rage::file("scrypt-log-n-14.age");
    let plain = decrypt_with_passphrase(&at_cap, &pass("pw")).unwrap();
    assert_eq!(&plain[..], b"x");
    let above = rage::file("scrypt-log-n-15.age");
    let err = decrypt_with_passphrase(&above, &pass("pw")).unwrap_err();
    assert_eq!(err, CryptoError::WorkFactorTooHigh);
}

/// The header lines of an age file, read as text without Crystal's
/// parser: everything up to and including the `---` MAC line.
fn header_lines(file: &[u8]) -> Vec<String> {
    let mut lines = Vec::new();
    for line in file.split(|&b| b == b'\n') {
        let line = String::from_utf8(line.to_vec()).unwrap();
        let last = line.starts_with("--- ");
        lines.push(line);
        if last {
            return lines;
        }
    }
    panic!("no MAC line");
}

// What Crystal writes has the layout age writes, so age and rage
// remain a way into a vault. That age reads it rests on
// age_v1::rage: under the same file key, Crystal's code re-encodes
// age's own files byte for byte; and decision 0042's CCTV vectors.
#[test]
fn crystal_writes_what_age_reads() {
    let (age_secret, age_recipient) = rage::key_strings().swap_remove(0);
    let id = VaultIdentity::generate().unwrap();

    // identity.age: the version line, one scrypt stanza (a 16-byte
    // salt, the work factor) with its 32-byte body, the MAC; no
    // grease, as Go age writes it.
    let identity_age = id.seal_with_passphrase(&pass("correct horse")).unwrap();
    let lines = header_lines(identity_age.as_bytes());
    assert_eq!(lines.len(), 4, "{} header lines", lines.len());
    assert_eq!(lines[0], "age-encryption.org/v1");
    let args: Vec<&str> = lines[1].split(' ').collect();
    assert_eq!(args[..2], ["->", "scrypt"]);
    assert_eq!((args.len(), args[2].len()), (4, 22), "salt");
    assert_eq!(args[3], TEST_SCRYPT_LOG_N.to_string());
    assert_eq!(lines[2].len(), 43, "file key and tag, base64");
    assert_eq!(lines[3].len(), 4 + 43, "--- and the MAC");

    // It holds the identity as an age secret key string, of the same
    // form as the one age printed.
    let text = decrypt_with_passphrase(identity_age.as_bytes(), &pass("correct horse")).unwrap();
    let text = std::str::from_utf8(&text).unwrap();
    assert!(text.starts_with("AGE-SECRET-KEY-1"));
    assert_eq!(text.len(), age_secret.len());
    assert!(!text.bytes().any(|b| b.is_ascii_lowercase()));

    // vault.age: the version line, one X25519 stanza (a 32-byte share)
    // with its 32-byte body, the MAC; no grease.
    let vault = encrypt_to_recipients(b"notes", &[id.recipient()]).unwrap();
    let lines = header_lines(vault.as_bytes());
    assert_eq!(lines.len(), 4, "{} header lines", lines.len());
    assert_eq!(lines[0], "age-encryption.org/v1");
    let args: Vec<&str> = lines[1].split(' ').collect();
    assert_eq!((args[..2].to_vec(), args.len()), (vec!["->", "X25519"], 3));
    assert_eq!(args[2].len(), 43, "share, base64");
    assert_eq!(lines[2].len(), 43, "file key and tag, base64");
    assert_eq!(lines[3].len(), 4 + 43, "--- and the MAC");
    assert_eq!(
        &decrypt_with_identity(vault.as_bytes(), &id).unwrap()[..],
        b"notes"
    );
    let recipient = id.recipient().to_string();
    assert!(recipient.starts_with("age1"));
    assert_eq!(recipient.len(), age_recipient.len());
}

#[test]
fn error_messages_are_fixed_text() {
    let file = sealed_with("pw", b"secret");
    let err = decrypt_with_passphrase(&file, &pass("hunter2")).unwrap_err();
    assert_eq!(err.to_string(), "wrong passphrase");
    assert!(!format!("{err:?}").contains("hunter2"));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn arbitrary_plaintext_round_trips(secret in proptest::collection::vec(any::<u8>(), 0..200_000)) {
        let id = VaultIdentity::generate().unwrap();
        let file = sealed_to(&id, &secret);
        prop_assert_eq!(&decrypt_with_identity(&file, &id).unwrap()[..], &secret[..]);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4))]

    #[test]
    fn arbitrary_plaintext_round_trips_by_passphrase(secret in proptest::collection::vec(any::<u8>(), 0..5_000)) {
        let file = sealed_with("pw", &secret);
        let plain = decrypt_with_passphrase(&file, &pass("pw")).unwrap();
        prop_assert_eq!(&plain[..], &secret[..]);
    }
}
