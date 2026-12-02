//! The age v1 header: version line, recipient stanzas and the `---` MAC
//! line (C2SP age, "Header").
//!
//! Derived from age-core 0.12.0, src/format.rs, and age 0.12.1,
//! src/format.rs and src/keys.rs (https://github.com/str4d/rage), used
//! under the MIT license: Copyright (c) 2019 Jack Grigg
//! (LICENSES/age-MIT.txt).
//!
//! Changes for Crystal: the nom parser and cookie-factory writer are
//! replaced by hand-written code over whole buffers, with the same grammar:
//!
//! ```text
//! header     = "age-encryption.org/v1" LF 1*stanza end-line
//! stanza     = "->" 1*(SP 1*VCHAR) LF *full-line final-line
//! full-line  = 64base64char LF
//! final-line = 0*63base64char LF      ; short, empty if necessary
//! end-line   = "---" SP 43base64char LF
//! ```
//!
//! Bodies are canonical unpadded base64 (`super::base64`). Differences
//! from age 0.12.1 (unchanged since 0.11.5), all toward the spec:
//! - the legacy stanza encodings (a missing body line, or a full last
//!   line with no short line after it) are refused, as the C2SP spec, Go
//!   age and the CCTV vectors `stanza_missing_body` and
//!   `stanza_missing_final_line` require; age 0.12.1 accepts them for
//!   files from its own beta versions, and never writes them;
//! - the header is capped at `MAX_HEADER` bytes and `MAX_STANZAS` stanzas;
//! - no grease stanza is written (optional in the spec; Go age writes
//!   none). Grease and other unknown stanzas are parsed and skipped.

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

use super::FILE_KEY_BYTES;
use super::base64;
use super::primitives::hkdf;

const V1_LINE: &[u8] = b"age-encryption.org/v1";
const STANZA_PREFIX: &[u8] = b"-> ";
const MAC_TAG: &[u8] = b"---";
const ENCODED_MAC_LEN: usize = 43;
/// Base64 characters per full body line.
const BODY_COLUMNS: usize = 64;
/// age's HKDF label for the header MAC key.
const HEADER_KEY_LABEL: &[u8] = b"header";

/// The largest header Crystal reads or writes. Crystal's own files have one
/// scrypt stanza or a few X25519 stanzas (well under 1 KiB); this matches
/// the 64 KiB `crypto::MAX_CIPHERTEXT` reserves for the header.
pub(super) const MAX_HEADER: usize = 64 << 10;

/// The most stanzas Crystal reads or writes. Each X25519 stanza costs a
/// Diffie-Hellman operation to try, so a planted header cannot make
/// decryption do thousands.
pub(super) const MAX_STANZAS: usize = 64;

/// A recipient stanza: a type tag, arguments, and a body (a wrapped file
/// key: ciphertext, not secret).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Stanza {
    pub(super) tag: String,
    pub(super) args: Vec<String>,
    pub(super) body: Vec<u8>,
}

/// A parsed header, borrowing the bytes its MAC covers.
#[derive(Debug)]
pub(super) struct Header<'a> {
    pub(super) stanzas: Vec<Stanza>,
    mac: [u8; 32],
    /// Everything from the version line up to and including `---`.
    mac_input: &'a [u8],
}

/// age's "arbitrary string": one or more ASCII characters 33 to 126.
fn is_arbitrary_string(s: &[u8]) -> bool {
    !s.is_empty() && s.iter().all(|c| (33..=126).contains(c))
}

/// The next line of `window` from `*pos`, without its LF, and moves past
/// it. None if no LF follows within `window`.
fn next_line<'a>(window: &'a [u8], pos: &mut usize) -> Option<&'a [u8]> {
    let rest = window.get(*pos..)?;
    let len = rest.iter().position(|&b| b == b'\n')?;
    *pos += len + 1;
    rest.get(..len)
}

/// Parses a stanza whose `-> ` line, without the prefix, is `first`; reads
/// its body lines from `window` at `*pos`.
fn parse_stanza(first: &[u8], window: &[u8], pos: &mut usize) -> Option<Stanza> {
    // "-> " then SP-separated arbitrary strings: an empty part (two
    // spaces, a trailing space, nothing at all) is not one.
    let mut parts = Vec::new();
    for part in first.split(|&b| b == b' ') {
        if !is_arbitrary_string(part) {
            return None;
        }
        // Checked ASCII above, so valid UTF-8.
        parts.push(String::from_utf8(part.to_vec()).ok()?);
    }
    let tag = parts.remove(0);

    // Full 64-column lines, then exactly one shorter line (possibly empty).
    let mut encoded = Vec::new();
    loop {
        let line = next_line(window, pos)?;
        if line.len() > BODY_COLUMNS {
            return None;
        }
        encoded.extend_from_slice(line);
        if line.len() < BODY_COLUMNS {
            break;
        }
    }
    // Rejects non-alphabet bytes, padding and non-canonical endings.
    let body = base64::decode(&encoded)?;
    Some(Stanza {
        tag,
        args: parts,
        body,
    })
}

/// Parses the header at the start of `input`. Returns it and the rest of
/// `input` (the payload). None for anything outside the grammar above,
/// for an unknown version, and past `MAX_HEADER` or `MAX_STANZAS`. The MAC
/// is not checked here: that needs the file key (`Header::verify_mac`).
pub(super) fn parse(input: &[u8]) -> Option<(Header<'_>, &[u8])> {
    let window = input.get(..input.len().min(MAX_HEADER))?;
    let mut pos = 0;
    if next_line(window, &mut pos)? != V1_LINE {
        return None;
    }
    // Stanzas, until the first line that does not start one.
    let mut stanzas = Vec::new();
    let (end_start, end_line) = loop {
        let line_start = pos;
        let line = next_line(window, &mut pos)?;
        let Some(first) = line.strip_prefix(STANZA_PREFIX) else {
            break (line_start, line);
        };
        if stanzas.len() == MAX_STANZAS {
            return None;
        }
        stanzas.push(parse_stanza(first, window, &mut pos)?);
    };
    // That line must be the end line: "---", SP, the canonical base64 MAC.
    let encoded = end_line.strip_prefix(MAC_TAG)?.strip_prefix(b" ")?;
    if stanzas.is_empty() || encoded.len() != ENCODED_MAC_LEN {
        return None;
    }
    let mac = base64::decode(encoded)?.try_into().ok()?;
    let header = Header {
        stanzas,
        mac,
        mac_input: input.get(..end_start + MAC_TAG.len())?,
    };
    Some((header, input.get(pos..)?))
}

/// HMAC-SHA-256 keyed with HKDF(salt empty, "header", file key), as age
/// computes the header MAC. None cannot happen (HMAC takes any key
/// length); it keeps this free of panics.
fn header_mac(file_key: &[u8; FILE_KEY_BYTES]) -> Option<Hmac<Sha256>> {
    let key = hkdf(&[], HEADER_KEY_LABEL, file_key);
    Hmac::<Sha256>::new_from_slice(&*key).ok()
}

impl Header<'_> {
    /// Whether the MAC matches under `file_key`; compared in constant time.
    pub(super) fn verify_mac(&self, file_key: &[u8; FILE_KEY_BYTES]) -> bool {
        let Some(mut mac) = header_mac(file_key) else {
            return false;
        };
        mac.update(self.mac_input);
        mac.verify_slice(&self.mac).is_ok()
    }
}

/// The header up to and including `---`, exactly as age writes it. None
/// for no stanzas, more than `MAX_STANZAS`, or a tag or argument that is
/// not an arbitrary string.
fn write_minus_mac(stanzas: &[Stanza]) -> Option<Vec<u8>> {
    if stanzas.is_empty() || stanzas.len() > MAX_STANZAS {
        return None;
    }
    let mut out = Vec::new();
    out.extend_from_slice(V1_LINE);
    out.push(b'\n');
    for stanza in stanzas {
        out.extend_from_slice(STANZA_PREFIX);
        if !is_arbitrary_string(stanza.tag.as_bytes()) {
            return None;
        }
        out.extend_from_slice(stanza.tag.as_bytes());
        for arg in &stanza.args {
            if !is_arbitrary_string(arg.as_bytes()) {
                return None;
            }
            out.push(b' ');
            out.extend_from_slice(arg.as_bytes());
        }
        out.push(b'\n');
        let encoded = base64::encode(&stanza.body);
        for line in encoded.as_bytes().chunks(BODY_COLUMNS) {
            out.extend_from_slice(line);
            out.push(b'\n');
        }
        // The last line must be short: empty if the body fills its lines
        // exactly (including an empty body).
        if encoded.len().is_multiple_of(BODY_COLUMNS) {
            out.push(b'\n');
        }
    }
    out.extend_from_slice(MAC_TAG);
    Some(out)
}

/// The complete header for `stanzas`, with its MAC under `file_key`. None
/// as for `write_minus_mac`, and for a header over `MAX_HEADER`, which
/// Crystal could not read back.
pub(super) fn write(stanzas: &[Stanza], file_key: &[u8; FILE_KEY_BYTES]) -> Option<Vec<u8>> {
    let mut out = write_minus_mac(stanzas)?;
    let mut mac = header_mac(file_key)?;
    mac.update(&out);
    let tag = mac.finalize().into_bytes();
    out.push(b' ');
    out.extend_from_slice(base64::encode(&tag).as_bytes());
    out.push(b'\n');
    (out.len() <= MAX_HEADER).then_some(out)
}

#[cfg(test)]
mod tests;
