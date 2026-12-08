//! Tests of `crypto` (`super`), in a file of their own so
//! the code file stays short (step AR10).

use proptest::prelude::*;

use super::*;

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

/// A passphrase's bytes; `Passphrase` itself hands them only to age.
fn bytes(p: &Passphrase) -> &[u8] {
    &p.0
}

fn text(p: &Passphrase) -> &str {
    std::str::from_utf8(bytes(p)).unwrap()
}

// decision 0097: the embedded list is the BIP39 English list: 2048 sorted,
// unique lower-case words of 3 to 8 letters, unique in their first four
// letters, from "abandon" to "zoo", and no other bytes.
#[test]
fn word_list_has_the_bip39_shape() {
    let words: Vec<&str> = WORD_LIST.lines().collect();
    assert_eq!(words.len(), 1 << WORD_BITS);
    assert_eq!(WORD_LIST.len(), 13_116);
    assert!(WORD_LIST.ends_with("zoo\n"));
    assert_eq!(words.first(), Some(&"abandon"));
    assert!(words.windows(2).all(|w| w[0] < w[1]), "sorted and unique");
    for w in &words {
        assert!((3..=MAX_WORD_LEN).contains(&w.len()), "{w}");
        assert!(w.bytes().all(|b| b.is_ascii_lowercase()), "{w}");
    }
    let prefixes: std::collections::HashSet<&str> =
        words.iter().map(|w| &w[..w.len().min(4)]).collect();
    assert_eq!(prefixes.len(), words.len());
}

// decision 0097: as age makes them, 10 list words, joined by spaces.
#[test]
fn generated_passphrase_has_ages_form() {
    let code = Passphrase::generate().unwrap();
    let shown = text(&code);
    let words: Vec<&str> = shown.split(' ').collect();
    assert_eq!(words.len(), WORD_COUNT);
    assert!(words.iter().all(|w| is_word(w.as_bytes())), "{shown}");
    assert!(shown.len() <= MAX_LEN);
    // 2^-110 chance of a false failure.
    assert_ne!(bytes(&code), bytes(&Passphrase::generate().unwrap()));
}

// The bit split: 11 bits a word, big-endian, every bit used once, so
// indices 0 and 2047 are reachable at every position and no bit is
// shared between two words.
#[test]
fn eleven_bits_split_the_draw_exactly() {
    assert_eq!(RANDOM_BYTES, 14);
    for i in 0..WORD_COUNT {
        assert_eq!(eleven_bits(&[0; RANDOM_BYTES], i * WORD_BITS), 0);
        assert_eq!(eleven_bits(&[0xff; RANDOM_BYTES], i * WORD_BITS), 2047);
    }
    // Setting one bit of the 110 changes exactly one word, by the bit's
    // weight within it.
    for bit in 0..WORD_COUNT * WORD_BITS {
        let mut bytes = [0u8; RANDOM_BYTES];
        bytes[bit / 8] = 0x80 >> (bit % 8);
        for i in 0..WORD_COUNT {
            let want = if bit / WORD_BITS == i {
                1 << (WORD_BITS - 1 - bit % WORD_BITS)
            } else {
                0
            };
            assert_eq!(
                eleven_bits(&bytes, i * WORD_BITS),
                want,
                "bit {bit}, word {i}"
            );
        }
    }
    assert_eq!(word(2047), Some("zoo"));
    assert_eq!(word(2048), None);
}

// The words come from the random bytes exactly as BIP39 reads entropy:
// the first ten words of the published BIP39 English vectors (Trezor's
// python-mnemonic test vectors) for 16-byte entropies, from their first 14
// bytes. A slip in which bits a word takes would cost the passphrase most
// of its 110 bits and still give list words (found by mutation testing).
#[test]
fn words_come_from_the_bits_as_bip39_reads_them() {
    for (byte, want) in [
        (
            0x00,
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon",
        ),
        (
            0x7f,
            "legal winner thank year wave sausage worth useful legal winner",
        ),
        (
            0x80,
            "letter advice cage absurd amount doctor acoustic avoid letter advice",
        ),
        (0xff, "zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo"),
    ] {
        let words = Passphrase::from_random(&[byte; RANDOM_BYTES]).unwrap();
        assert_eq!(text(&words), want, "entropy {byte:#04x}");
    }
}

// The passphrase buffers are sized once, for the longest passphrase the
// list allows, so neither generating nor normalizing reallocates and
// leaves an unwiped copy (found by mutation testing).
#[test]
fn max_len_fits_the_longest_passphrase() {
    let longest = WORD_LIST.lines().map(str::len).max().unwrap();
    assert_eq!(MAX_LEN, WORD_COUNT * longest + WORD_COUNT - 1);
    let long_word = WORD_LIST.lines().find(|w| w.len() == longest).unwrap();
    let typed = vec![long_word.to_ascii_uppercase(); WORD_COUNT].join("-");
    let normalized = pass(&typed).normalized().unwrap();
    assert_eq!(normalized.0.len(), MAX_LEN);
    assert_eq!(normalized.0.capacity(), MAX_LEN);
}

// Only a passphrase as generated can be shown.
#[test]
fn only_a_generated_passphrase_is_shown() {
    let code = Passphrase::generate().unwrap();
    assert_eq!(code.shown_code(), Some(bytes(&code)));
    let shown = "orbit velvet cable plunge mixed sugar vacant rookie glove tunnel";
    assert_eq!(pass(shown).shown_code(), Some(shown.as_bytes()));
    for typed in [
        "Orbit velvet cable plunge mixed sugar vacant rookie glove tunnel",
        "orbit-velvet-cable-plunge-mixed-sugar-vacant-rookie-glove-tunnel",
        "orbit velvet cable plunge mixed sugar vacant rookie glove",
        "orbit velvet cable plunge mixed sugar vacant rookie glove tunnel zoo",
        "orbit  velvet cable plunge mixed sugar vacant rookie glove tunnel",
        "orbit velvet cable plunge mixed sugar vacant rookie glove tunnel ",
        "orbit velvet cable plunge mixed sugar vacant rookie glove tunne\x1b",
        "orbit velvet cable plunge mixed sugar vacant rookie glove tunnelx",
        "7KQM-3XHV-R9TD-2BWN-QF8A",
    ] {
        assert_eq!(pass(typed).shown_code(), None, "{typed}");
    }
}

#[test]
fn normalized_reads_words_typed_another_way() {
    let shown = "orbit velvet cable plunge mixed sugar vacant rookie glove tunnel";
    let typed = |s: &str| pass(s).normalized().map(|p| text(&p).to_owned());
    assert_eq!(typed(shown), None, "already as generated");
    for other in [
        "ORBIT VELVET CABLE PLUNGE MIXED SUGAR VACANT ROOKIE GLOVE TUNNEL",
        "orbit-velvet-cable-plunge-mixed-sugar-vacant-rookie-glove-tunnel",
        "--Orbit--Velvet- -cable-plunge mixed-sugar-vacant-rookie-glove-tunnel- ",
        "orbit  velvet cable plunge mixed sugar vacant rookie glove tunnel",
    ] {
        assert_eq!(typed(other).as_deref(), Some(shown), "{other}");
    }
    // Not 10 list words: tried as typed only.
    for other in [
        "orbit-velvet-cable-plunge-mixed-sugar-vacant-rookie-glove",
        "orbit-velvet-cable-plunge-mixed-sugar-vacant-rookie-glove-tunnel-zoo",
        "orbit-velvet-cable-plunge-mixed-sugar-vacant-rookie-glove-tunnelx",
        "orbitvelvet-cable-plunge-mixed-sugar-vacant-rookie-glove-tunnel",
        "orbit_velvet-cable-plunge-mixed-sugar-vacant-rookie-glove-tunnel",
        "orbit\tvelvet-cable-plunge-mixed-sugar-vacant-rookie-glove-tunnel",
        "orbi velvet cable plunge mixed sugar vacant rookie glove tunnel",
        "Ärbit velvet cable plunge mixed sugar vacant rookie glove tunnel",
        "7KQM-3XHV-R9TD-2BWN-QF8A",
        "7kqm 3xhv r9td 2bwn qf8a",
        "correct horse battery staple",
    ] {
        assert_eq!(typed(other), None, "{other}");
    }
}

proptest! {
    // A generated passphrase, typed in any case with spaces or hyphens
    // between its words, reads back as itself; as generated, it needs no
    // normalizing.
    #[test]
    fn generated_passphrases_normalize_to_themselves(
        upper in proptest::collection::vec(any::<bool>(), WORD_COUNT),
        separators in proptest::collection::vec("[ -]{1,3}", WORD_COUNT - 1),
    ) {
        let code = Passphrase::generate().unwrap();
        prop_assert!(code.normalized().is_none());
        let mut typed = String::new();
        for (i, w) in text(&code).split(' ').enumerate() {
            if i > 0 {
                typed.push_str(&separators[i - 1]);
            }
            typed.push_str(&if upper[i] { w.to_uppercase() } else { w.to_owned() });
        }
        let back = pass(&typed).normalized();
        if typed == text(&code) {
            prop_assert!(back.is_none());
        } else {
            let Some(back) = back else {
                return Err(TestCaseError::fail(format!("not read: {typed}")));
            };
            prop_assert_eq!(bytes(&back), bytes(&code));
        }
    }
}

fn sealed_to(identity: &VaultIdentity, secret: &[u8]) -> Vec<u8> {
    encrypt_to_recipients(secret, &[&identity.recipient()])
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
    use crate::os::harden::MEMLOCK_FLOOR;
    assert_eq!(fitting_log_n(Some(MEMLOCK_FLOOR)), ENCRYPT_LOG_N);
}

// Vaults sealed at log N 18, before the factor rose to 20, open on
// every device at the floor; a passwd moves them to 20.
#[test]
fn older_factor_still_opens_at_the_floor() {
    use crate::os::harden::MEMLOCK_FLOOR;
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
    // What `crystal passwd` writes in its middle step: two pq stanzas.
    let file = encrypt_to_recipients(b"vault", &[&a.recipient(), &b.recipient()]).unwrap();
    assert_eq!(stanza_tags(&file.0), ["mlkem768x25519", "mlkem768x25519"]);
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
    assert_eq!(err, CryptoError::NoPassphraseStanza);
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

    // Another passphrase does not open it.
    let err = VaultIdentity::open_with_passphrase(&file.0, &pass("other")).err();
    assert_eq!(err, Some(CryptoError::WrongPassphrase));

    // Decrypts, but is not an identity; or is the key in lower case,
    // which age's parser refuses for identities.
    let junk = sealed_with("pw", b"not a key");
    let err = VaultIdentity::open_with_passphrase(&junk, &pass("pw")).err();
    assert_eq!(err, Some(CryptoError::NotAVaultKey));
    let lower = id.0.to_string().expose_secret().to_lowercase();
    let lower = sealed_with("pw", lower.as_bytes());
    let err = VaultIdentity::open_with_passphrase(&lower, &pass("pw")).err();
    assert_eq!(err, Some(CryptoError::NotAVaultKey));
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
    // Bytes appended after the last chunk are refused too.
    let longer = [&file[..], b"x"].concat();
    assert_eq!(
        decrypt_with_identity(&longer, &id).unwrap_err(),
        CryptoError::PayloadDamaged
    );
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
    assert_eq!(err, CryptoError::BadHeader);
    let err = decrypt_with_identity(&mixed, &id).unwrap_err();
    assert_eq!(err, CryptoError::BadHeader);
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
    assert_eq!(
        err,
        CryptoError::WorkFactorTooHigh {
            required: 40,
            allowed: scrypt_policy().max_decrypt
        }
    );
    assert!(err.to_string().contains("2^40"));
}

#[test]
fn size_limits_are_checked_first() {
    let id = VaultIdentity::generate().unwrap();
    let huge = vec![0u8; MAX_CIPHERTEXT + 1];
    let err = decrypt_with_identity(&huge, &id).unwrap_err();
    assert_eq!(err, CryptoError::CiphertextTooLarge);
    let err = decrypt_with_passphrase(&huge, &pass("pw")).unwrap_err();
    assert_eq!(err, CryptoError::CiphertextTooLarge);
    // Exactly the limit is read (and refused for what it holds): the limit
    // is the largest file, not one byte less (found by mutation testing).
    let at_limit = decrypt_with_identity(&huge[..MAX_CIPHERTEXT], &id).unwrap_err();
    assert_eq!(at_limit, CryptoError::BadHeader);
    let err = encrypt_to_recipients(&huge[..MAX_PLAINTEXT + 1], &[&id.recipient()]).err();
    assert_eq!(err, Some(CryptoError::PlaintextTooLarge));

    // The largest plaintext fits within MAX_CIPHERTEXT.
    let max = encrypt_to_recipients(&huge[..MAX_PLAINTEXT], &[&id.recipient()]).unwrap();
    assert!(max.0.len() <= MAX_CIPHERTEXT);
    assert_eq!(
        decrypt_with_identity(&max.0, &id).unwrap().len(),
        MAX_PLAINTEXT
    );
}

/// An age file written straight through age's scrypt recipient at work
/// factor `log_n`, as an older Crystal or another age tool could have.
fn sealed_at_log_n(p: &str, log_n: u8, secret: &[u8]) -> Vec<u8> {
    let mut recipient = age::scrypt::Recipient::new(pass(p).secret().unwrap());
    recipient.set_work_factor(log_n);
    encrypt(&[&recipient], secret).unwrap().0
}

// decision 0027: files written at up to 16 times Crystal's own cost
// (log N + 4 in tests) still open; one more is refused before any
// scrypt work.
#[test]
fn work_factors_up_to_the_cap_open() {
    assert_eq!(scrypt_policy().max_decrypt, TEST_SCRYPT_LOG_N + 4);
    let at_cap = sealed_at_log_n("pw", TEST_SCRYPT_LOG_N + 4, b"x");
    let plain = decrypt_with_passphrase(&at_cap, &pass("pw")).unwrap();
    assert_eq!(&plain[..], b"x");
    let above = sealed_at_log_n("pw", TEST_SCRYPT_LOG_N + 5, b"x");
    let err = decrypt_with_passphrase(&above, &pass("pw")).unwrap_err();
    assert_eq!(
        err,
        CryptoError::WorkFactorTooHigh {
            required: TEST_SCRYPT_LOG_N + 5,
            allowed: TEST_SCRYPT_LOG_N + 4
        }
    );
}

/// The header lines of an age file, read as text without age's parser:
/// everything up to and including the `---` MAC line.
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

/// The stanza tags of an age file in order, age's random grease stanza
/// (a tag ending in `-grease`) left out.
fn stanza_tags(file: &[u8]) -> Vec<String> {
    header_lines(file)
        .iter()
        .filter_map(|line| line.strip_prefix("-> "))
        .map(|args| args.split(' ').next().unwrap().to_owned())
        .filter(|tag| !tag.ends_with("-grease"))
        .collect()
}

// Decision 0093: what Crystal writes. identity.age is one scrypt stanza
// holding the pq key's text; vault.age one mlkem768x25519 stanza (and
// age's grease) and nothing else. Go age reads both
// (src/storage/crypto/go_age.rs, by hand).
#[test]
fn files_have_the_layout_age_writes() {
    let id = VaultIdentity::generate().unwrap();

    // identity.age: the version line, one scrypt stanza (a 16-byte salt,
    // the work factor) with its 32-byte body, the MAC; age adds no
    // grease beside scrypt.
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

    // It holds the identity as age's post-quantum secret key string,
    // upper case, which age parses back to the same key.
    let text = decrypt_with_passphrase(identity_age.as_bytes(), &pass("correct horse")).unwrap();
    let text = std::str::from_utf8(&text).unwrap();
    assert!(text.starts_with("AGE-SECRET-KEY-PQ-1"), "pq identity");
    assert!(!text.bytes().any(|b| b.is_ascii_lowercase()));
    let parsed: age::pq::Identity = text.parse().unwrap();
    assert_eq!(parsed.to_public().to_string(), id.recipient().to_string());

    // vault.age: one mlkem768x25519 stanza, its one argument the 1120-byte
    // encapsulation, its body the 32-byte wrapped file key.
    let vault = encrypt_to_recipients(b"notes", &[&id.recipient()]).unwrap();
    assert_eq!(stanza_tags(vault.as_bytes()), ["mlkem768x25519"]);
    let lines = header_lines(vault.as_bytes());
    assert_eq!(lines[0], "age-encryption.org/v1");
    let at = lines
        .iter()
        .position(|l| l.starts_with("-> mlkem768x25519 "))
        .unwrap();
    let args: Vec<&str> = lines[at].split(' ').collect();
    assert_eq!(args.len(), 3);
    assert_eq!(
        args[2].len(),
        (1120_usize * 4).div_ceil(3),
        "encapsulation, base64"
    );
    assert_eq!(lines[at + 1].len(), 43, "file key and tag, base64");
    assert_eq!(
        &decrypt_with_identity(vault.as_bytes(), &id).unwrap()[..],
        b"notes"
    );
    assert!(id.recipient().to_string().starts_with("age1pq1"));
}

// An armored (PEM-style) age file is refused: Crystal never writes one,
// and age's `armor` feature is off.
#[test]
fn armored_files_are_refused() {
    let id = VaultIdentity::generate().unwrap();
    let armored = b"-----BEGIN AGE ENCRYPTED FILE-----\nYWdl\n-----END AGE ENCRYPTED FILE-----\n";
    let err = decrypt_with_identity(armored, &id).unwrap_err();
    assert_eq!(err, CryptoError::BadHeader);
}

// Every CryptoError is one sentence of Crystal's own text (decision
// 0096): age's errors are matched by variant, never formatted, so nothing
// from a file, a key or a passphrase (and none of age's translated
// messages) reaches a message. Each cause has its own message. The match
// makes a new variant fail to compile here until it is listed.
// decision 0096: each age error maps to its own cause, also the ones
// Crystal's calls never meet with in-memory files and its own recipients
// (age's variants only, never its text; found by mutation testing).
#[test]
fn every_age_error_maps_to_its_own_cause() {
    use CryptoError as C;
    use age::{DecryptError as D, EncryptError as E};
    use std::io::{Error, ErrorKind};
    assert_eq!(map_encrypt_error(E::MissingRecipients), C::NoRecipients);
    assert_eq!(
        map_encrypt_error(E::MixedRecipientAndPassphrase),
        C::RecipientsRefused
    );
    assert_eq!(
        map_encrypt_error(E::LegacyEncryptionDisabled),
        C::RecipientsRefused
    );
    assert_eq!(
        map_encrypt_error(E::Io(Error::other("x"))),
        C::EncryptWriteFailed
    );
    let io = |kind: ErrorKind| D::Io(Error::from(kind));
    for expect in [Expect::Key, Expect::Passphrase] {
        let map = |e: &D, is_v1| map_decrypt_error(e, expect, is_v1);
        assert_eq!(map(&io(ErrorKind::UnexpectedEof), true), C::HeaderTruncated);
        assert_eq!(map(&io(ErrorKind::BrokenPipe), true), C::HeaderReadFailed);
        assert_eq!(map(&D::UnknownFormat, false), C::NotAge);
        assert_eq!(map(&D::UnknownFormat, true), C::BadHeader);
        assert_eq!(map(&D::InvalidMac, true), C::BadMac);
    }
    assert_eq!(
        map_payload_error(ErrorKind::BrokenPipe),
        C::PayloadReadFailed
    );
}

#[test]
fn error_messages_are_one_distinct_sentence_each() {
    let file = sealed_with("pw", b"secret");
    let err = decrypt_with_passphrase(&file, &pass("hunter2")).unwrap_err();
    assert_eq!(err.to_string(), "wrong passphrase");
    assert!(!format!("{err:?}").contains("hunter2"));

    let all = [
        CryptoError::WrongPassphrase,
        CryptoError::NoPassphraseStanza,
        CryptoError::NotForThisKey,
        CryptoError::WorkFactorTooHigh {
            required: 23,
            allowed: 22,
        },
        CryptoError::BadHeader,
        CryptoError::BadMac,
        CryptoError::NotAge,
        CryptoError::HeaderTruncated,
        CryptoError::HeaderReadFailed,
        CryptoError::AgeUnexpected,
        CryptoError::PayloadTruncated,
        CryptoError::PayloadDamaged,
        CryptoError::PayloadReadFailed,
        CryptoError::CiphertextTooLarge,
        CryptoError::HeaderTooLarge,
        CryptoError::PlaintextTooLarge,
        CryptoError::NotAVaultKey,
        CryptoError::RandomFailed,
        CryptoError::NoRecipients,
        CryptoError::RecipientsRefused,
        CryptoError::EncryptWriteFailed,
        CryptoError::PassphraseNotText,
    ];
    let mut seen = std::collections::HashSet::new();
    for e in all {
        match e {
            CryptoError::WrongPassphrase
            | CryptoError::NoPassphraseStanza
            | CryptoError::NotForThisKey
            | CryptoError::WorkFactorTooHigh { .. }
            | CryptoError::BadHeader
            | CryptoError::BadMac
            | CryptoError::NotAge
            | CryptoError::HeaderTruncated
            | CryptoError::HeaderReadFailed
            | CryptoError::AgeUnexpected
            | CryptoError::PayloadTruncated
            | CryptoError::PayloadDamaged
            | CryptoError::PayloadReadFailed
            | CryptoError::CiphertextTooLarge
            | CryptoError::HeaderTooLarge
            | CryptoError::PlaintextTooLarge
            | CryptoError::NotAVaultKey
            | CryptoError::RandomFailed
            | CryptoError::NoRecipients
            | CryptoError::RecipientsRefused
            | CryptoError::EncryptWriteFailed
            | CryptoError::PassphraseNotText => {}
        }
        let text = e.to_string();
        assert!(!text.is_empty());
        assert!(text.chars().all(|c| !c.is_control()), "{text:?}");
        // One sentence: no full stop inside, none at the end.
        assert!(!text.contains(". ") && !text.ends_with('.'), "{text:?}");
        assert!(seen.insert(text.clone()), "shared message {text:?}");
    }
}

/// Where the header of the age file `file` ends: after its MAC line.
fn header_len(file: &[u8]) -> usize {
    let mac = file.windows(4).position(|w| w == b"\n---").unwrap() + 1;
    mac + file[mac..].iter().position(|b| *b == b'\n').unwrap() + 1
}

#[test]
fn headers_over_the_limit_are_refused_before_age_parses_them() {
    // Crystal's largest header, two `pq` stanzas and grease (`passwd`),
    // stays under half the limit, whatever size age draws for the grease.
    let id = VaultIdentity::generate().unwrap();
    let next = VaultIdentity::generate().unwrap().vault_recipient();
    for _ in 0..50 {
        let file = id.vault_recipient().encrypt_with(&next, b"x").unwrap();
        assert!(header_len(file.as_bytes()) < MAX_HEADER / 2);
    }
    // A planted header of empty stanzas (the costliest for age's parse,
    // which starts again at every line) in front of a real file's.
    let file = sealed_to(&id, b"notes");
    let planted = |stanzas: usize| {
        let mut bytes = AGE_V1_LINE.to_vec();
        bytes.extend(b"-> x\n\n".repeat(stanzas));
        bytes.extend_from_slice(&file[AGE_V1_LINE.len()..]);
        bytes
    };
    let over = planted(MAX_HEADER / 6);
    assert!(header_len(&over) > MAX_HEADER);
    let start = std::time::Instant::now();
    assert_eq!(
        decrypt_with_identity(&over, &id).unwrap_err(),
        CryptoError::HeaderTooLarge
    );
    assert!(start.elapsed() < std::time::Duration::from_millis(100));
    // Just within the limit, age reads it (and refuses it for its MAC).
    let under = planted((MAX_HEADER - header_len(&file)) / 6);
    assert!(header_len(&under) <= MAX_HEADER);
    assert_eq!(
        decrypt_with_identity(&under, &id).unwrap_err(),
        CryptoError::BadMac
    );
    // Not an age v1 file, or a short one without a MAC line: the real
    // cause, not the limit.
    let mut other = b"age-encryption.org/v2\n".to_vec();
    other.resize(MAX_HEADER * 2, b'a');
    assert_eq!(
        decrypt_with_identity(&other, &id).unwrap_err(),
        CryptoError::NotAge
    );
    let cut = &planted(10)[..AGE_V1_LINE.len() + 60];
    assert_eq!(
        decrypt_with_identity(cut, &id).unwrap_err(),
        CryptoError::HeaderTruncated
    );
    // The passphrase file is read the same way.
    assert_eq!(
        decrypt_with_passphrase(&over, &pass("pw")).unwrap_err(),
        CryptoError::HeaderTooLarge
    );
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

/// One vault key for the hostile-bytes cases: making a pq key per case
/// would dominate the run.
static HOSTILE_KEY: std::sync::LazyLock<VaultIdentity> =
    std::sync::LazyLock::new(|| VaultIdentity::generate().unwrap());

proptest! {
    // Hostile files (threat A1, decision 0088): any bytes, alone or after
    // a valid version line so age's stanza and MAC parsing is reached,
    // are refused through the crypto boundary with an error, never a
    // panic. `scripts/long-tests.sh` runs a million cases.
    #[test]
    fn hostile_bytes_are_refused(
        bytes in proptest::collection::vec(any::<u8>(), 0..4096),
        headed in any::<bool>(),
    ) {
        let file = if headed {
            [&b"age-encryption.org/v1\n-> "[..], &bytes].concat()
        } else {
            bytes
        };
        prop_assert!(decrypt_with_identity(&file, &HOSTILE_KEY).is_err());
        prop_assert!(decrypt_with_passphrase(&file, &pass("pw")).is_err());
    }
}

// Each kind of damage reports its own cause (decision 0096), found by
// age's error variant or, in the payload, by the `io::ErrorKind`.
#[test]
fn each_damage_reports_its_own_cause() {
    const CHUNK: usize = 64 << 10;
    let id = VaultIdentity::generate().unwrap();
    let file = sealed_to(&id, &vec![7u8; CHUNK + 100]);
    let (body, mac, payload) = parts(&file);
    let first_end = payload + 16 + CHUNK + 16;
    let open = |b: &[u8]| decrypt_with_identity(b, &id).unwrap_err();
    let flipped = |at: usize| {
        let mut bad = file.clone();
        bad[at] ^= 1;
        open(&bad)
    };

    use CryptoError as C;
    for cut in [0, 5, body + 3, mac, mac + 10, payload, payload + 8] {
        assert_eq!(open(&file[..cut]), C::HeaderTruncated, "cut at {cut}");
    }
    assert_eq!(open(b"hello world"), C::BadHeader);
    let v2 = [b"age-encryption.org/v2".as_slice(), &file[21..]].concat();
    assert_eq!(open(&v2), C::NotAge);
    // A stanza or MAC character set to `with` (not a random bit flip: the
    // stanza's characters are random, and a flip turns 6 of the 64 base64
    // letters into non-base64 ones, which was a flaky test).
    let set = |at: usize, with: u8| {
        let mut bad = file.clone();
        bad[at] = if bad[at] == with { with + 1 } else { with };
        open(&bad)
    };
    // A MAC that still parses but does not match.
    assert_eq!(set(mac + 6, b'B'), C::BadMac);
    // A damaged pq stanza that still parses looks like one for another key
    // (see NotForThisKey).
    assert_eq!(set(body + 2, b'B'), C::NotForThisKey);
    // One that no longer parses is a malformed header, as is a MAC line
    // with a character outside base64: age says `UnknownFormat`, but the
    // file starts as age v1, so not `NotAge` (found by QA8).
    for c in *b"*.@{" {
        assert_eq!(set(body + 2, c), C::BadHeader, "stanza {:?}", c as char);
        assert_eq!(set(mac + 6, c), C::BadHeader, "MAC {:?}", c as char);
    }
    let other = VaultIdentity::generate().unwrap();
    assert_eq!(
        decrypt_with_identity(&file, &other).unwrap_err(),
        C::NotForThisKey
    );

    for cut in [payload + 16, first_end] {
        assert_eq!(open(&file[..cut]), C::PayloadTruncated, "cut at {cut}");
    }
    for at in [payload + 2, payload + 20, file.len() - 1] {
        assert_eq!(flipped(at), C::PayloadDamaged, "flip at {at}");
    }
    assert_eq!(open(&file[..file.len() - 3]), C::PayloadDamaged);

    // The wrong kind of file for the key or passphrase given.
    assert_eq!(
        decrypt_with_passphrase(&file, &pass("pw")).unwrap_err(),
        C::NoPassphraseStanza
    );
    let by_pass = sealed_with("pw", b"x");
    assert_eq!(
        decrypt_with_identity(&by_pass, &id).unwrap_err(),
        C::NotForThisKey
    );
}
