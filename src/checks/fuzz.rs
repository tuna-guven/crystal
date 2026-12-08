//! Entry points for the fuzz targets in fuzz/ (docs/development/testing.md;
//! roadmap step S11b). Compiled only with `cfg(fuzzing)`, which cargo-fuzz
//! sets: Crystal's normal and release builds export nothing from here.
//! Each function takes arbitrary bytes and must never panic, hang or
//! allocate without bound; the round trips also check their results.

use zeroize::Zeroizing;

use crate::md::blocks::{add_id, blocks as note_blocks};
use crate::md::render::{Kind, render_shown};
use crate::md::safe::sanitize as sanitize_text;
use crate::screens::shell::keys::{Decoder, Key};
use crate::storage::crypto::{self, Passphrase, VaultIdentity};
use crate::storage::vault::{codec, padme};
use crate::ui::grid::is_forbidden;

/// The renderer on hostile note text (A3): the first byte picks the
/// width (0 to 255 columns), the second Markdown or plain text (bit 0)
/// with or without indented sections (bit 1), and whether the first
/// `[!secret]` callout is drawn whole (bit 2, MD11), the rest
/// is the note, as UTF-8 with invalid bytes replaced (notes are UTF-8).
pub fn render(data: &[u8]) {
    let [width, kind_byte, text @ ..] = data else {
        return;
    };
    let kind = if kind_byte & 1 == 0 {
        Kind::Markdown
    } else {
        Kind::Plain
    };
    let text = String::from_utf8_lossy(text);
    let shown: &[usize] = if kind_byte & 4 == 0 { &[] } else { &[0] };
    let _ = render_shown(&text, kind, u16::from(*width), kind_byte & 2 == 0, shown);
}

/// The key decoder on hostile terminal input: keys, pastes and mouse
/// reports (decision 0073). The first byte cuts the rest into two reads,
/// the first of them full, so a sequence split anywhere is reached. A
/// paste never carries a control or BiDi character but `\n` and `\t`.
pub fn keys(data: &[u8]) {
    let [at, rest @ ..] = data else {
        return;
    };
    let (first, second) = rest.split_at(usize::from(*at).min(rest.len()));
    let mut decoder = Decoder::new();
    let mut out = Vec::new();
    decoder.feed(first, false, &mut out);
    decoder.feed(second, true, &mut out);
    for key in &out {
        if let Key::Paste { text, .. } = key {
            assert!(
                !text.contains(|c: char| c != '\n' && c != '\t' && is_forbidden(c)),
                "a paste kept a forbidden character"
            );
        }
    }
}

/// The blocks a link can point into, on hostile note text (A3, decision
/// 0075): every range is a char boundary inside the text, and `add_id`
/// either refuses or puts the id exactly at the block's end.
pub fn blocks(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    for block in note_blocks(&text) {
        assert!(
            text.get(block.text.clone()).is_some(),
            "a block is not a range of the text"
        );
        if let Some(id) = &block.id {
            assert!(
                text.get(id.clone()).is_some(),
                "an id is not a range of the text"
            );
        }
        if let (Some(end), Some(new)) = (block.end(), add_id(&text, &block, "f0zz1d")) {
            assert_eq!(&new[..end], &text[..end]);
            assert_eq!(&new[end..end + 8], " ^f0zz1d");
            assert_eq!(&new[end + 8..], &text[end..]);
        }
    }
}

/// The sanitizer on hostile text (A3).
pub fn sanitize(data: &[u8]) {
    let _ = sanitize_text(&String::from_utf8_lossy(data));
}

/// The age crate through Crystal's crypto boundary on hostile files
/// (A1, decision 0093): identity.age and vault.age both pass through
/// `crypto::decrypt_*` before anything is authenticated. The first byte
/// picks a mode: 0 decrypts the rest with a fixed `pq` key, 1 with a
/// passphrase (scrypt capped at log N 4 in fuzz builds, so a run stays
/// fast); 2 encrypts the rest to the fixed key and must decrypt it back
/// unchanged; 3 encrypts a fixed text, flips the bytes the rest names
/// (position, mask pairs), and decrypts, which reaches the header MAC and
/// the payload stream with otherwise valid files.
pub fn age(data: &[u8]) {
    let [mode, rest @ ..] = data else {
        return;
    };
    let identity = VaultIdentity::fixed_for_fuzzing();
    let recipient = identity.vault_recipient();
    match mode % 4 {
        0 => {
            let _ = crypto::decrypt_with_identity(rest, &identity);
        }
        1 => {
            let pass = Passphrase::new(Zeroizing::new(b"fuzz".to_vec())).expect("valid passphrase");
            let _ = crypto::decrypt_with_passphrase(rest, &pass);
        }
        2 => {
            let file = recipient
                .encrypt(rest)
                .expect("encrypting to a valid key cannot fail");
            let back = crypto::decrypt_with_identity(file.as_bytes(), &identity)
                .expect("own file must open");
            assert_eq!(&back[..], rest, "round trip changed the plaintext");
        }
        _ => {
            let plain = [0x42; 100];
            let mut file = recipient
                .encrypt(&plain)
                .expect("encrypting to a valid key cannot fail")
                .as_bytes()
                .to_vec();
            let mut changed = false;
            for &[low, high, mask] in rest.as_chunks::<3>().0 {
                let at = usize::from(u16::from_le_bytes([low, high])) % file.len();
                file[at] ^= mask;
                changed |= mask != 0;
            }
            match crypto::decrypt_with_identity(&file, &identity) {
                Ok(back) => assert!(!changed || back[..] == plain[..], "forged plaintext"),
                Err(_) => assert!(changed, "an unchanged file did not open"),
            }
        }
    }
}

/// The vault decoder after decryption: Padmé unpadding, then postcard
/// (format 1 or 2) with every limit and name rule (decision 0034).
pub fn vault(data: &[u8]) {
    if let Ok(frame) = padme::unpad(data) {
        let _ = codec::decode(frame);
    }
    let _ = codec::decode(data);
}
