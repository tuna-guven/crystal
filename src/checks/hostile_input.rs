//! Property tests at Crystal's trust boundaries (step AR5): the places
//! where bytes Crystal did not write come in. Each test feeds generated
//! hostile input through the real code path and checks the property an
//! auditor cares about, so a regression fails CI rather than waiting for a
//! fuzz campaign (fuzz/ covers the same entry points for longer runs).
//!
//! - Note text to the terminal (threat A3): any note, Markdown or plain,
//!   with raw HTML, escape sequences, C1 controls, BiDi overrides and
//!   hostile links, rendered, drawn and written as a frame, reaches the
//!   terminal as text and Crystal's own sequences only: no byte of the
//!   note can move the cursor, set the clipboard (OSC 52), retitle the
//!   window, open a link of its own or reorder text.
//! - Terminal input to keys (decisions 0047, 0073, 0074, 0079): any bytes
//!   the terminal sends, real sequences (pastes, mouse reports, theme
//!   replies) mixed with garbage and split across reads anywhere, decode
//!   without a panic, and no paste keeps a control or BiDi character.
//! - Decrypted vault bytes (threat A1, after the age layer, whose hostile
//!   bytes `crypto::tests::hostile_bytes_are_refused` covers): Padmé
//!   unpadding and the vault decoder refuse
//!   any bytes with an error, never a panic.

use proptest::prelude::*;
use proptest::sample::select;

use crate::md::link::clickable;
use crate::md::render::{Kind, render};
use crate::screens::shell::keys::{Decoder, Key};
use crate::ui::frame::{FrameWriter, draw};
use crate::ui::grid::{Grid, is_forbidden};

/// Pieces of hostile note text: HTML and script, terminal escapes (CSI,
/// OSC 52 clipboard, OSC 8 links, OSC 0 title, DCS), C1 controls, BiDi
/// and invisible characters, and links with schemes Crystal must never
/// make clickable, inside every Markdown construct that renders them.
const NOTE_PIECES: &[&str] = &[
    "<script>alert(1)</script>",
    "<img src=x onerror=alert(1)>",
    "<a href=\"javascript:alert(1)\">x</a>",
    "<!-- c -->",
    "\u{1b}[2J",
    "\u{1b}[31m",
    "\u{1b}]52;c;aGk=\u{7}",
    "\u{1b}]8;;https://evil.example\u{1b}\\",
    "\u{1b}]0;title\u{7}",
    "\u{1b}P1;2|x\u{1b}\\",
    "\u{9b}31m",
    "\u{9d}52;c;x\u{9c}",
    "\u{202E}",
    "\u{2066}",
    "\u{200B}",
    "\u{FEFF}",
    "\r",
    "\t",
    "\u{7f}",
    "[x](javascript:alert(1))",
    "[x](https://e.org/\u{1b}[31m)",
    "[x](https://e.org/a b)",
    "<https://ok.example/p?q=1>",
    "https://bare.example/x",
    "mailto:m@e.org",
    "[[note\u{1b}[2J]]",
    "![[embed]]",
    "`code \u{1b}[2J`",
    "\n```\n\u{1b}]52;c;x\u{7}\n```\n",
    "\n> [!secret]\n> hidden \u{1b}[2J\n",
    "\n> [!note]- title \u{202E}\n> body\n",
    "\n| a | \u{1b}[2J |\n|---|---|\n| <b>x</b> | y |\n",
    "$\\frac{a}{\u{1b}b}$",
    "%% comment \u{1b} %%",
    "==mark\u{1b}==",
    "[^1]\n\n[^1]: note \u{1b}]8;;x\u{1b}\\",
    "\n---\ntags: [a\u{1b}]\n---\n",
    "# heading \u{1b}[2J\n",
    "\n- [ ] task \u{9b}\n",
    "\n",
    " ",
];

/// Hostile note text: pieces from `NOTE_PIECES` mixed with any text.
fn hostile_note() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop_oneof![
            3 => select(NOTE_PIECES).prop_map(str::to_owned),
            1 => any::<String>().prop_map(|s| s.chars().take(12).collect()),
        ],
        0..24,
    )
    .prop_map(|pieces| pieces.concat())
}

/// Checks that one frame (`bytes`, as `ui::frame::draw` writes it) holds
/// only Crystal's own sequences: CSI with digits and `;` ending in `m`
/// (style) or `H` (cursor), and OSC 8 links whose target is empty (the
/// link's end) or an address `md::link::clickable` accepts, printable
/// ASCII only. Everything between them is text without a single control
/// or BiDi character. The error says what was found.
fn only_crystals_sequences(bytes: &[u8]) -> Result<(), String> {
    let text = std::str::from_utf8(bytes).map_err(|e| format!("not UTF-8: {e}"))?;
    let mut rest = text;
    while let Some(at) = rest.find('\u{1b}') {
        let (plain, sequence) = rest.split_at(at);
        if plain.contains(is_forbidden) {
            return Err(format!("a control or BiDi character in text: {plain:?}"));
        }
        let sequence = &sequence[1..];
        if let Some(csi) = sequence.strip_prefix('[') {
            let end = csi
                .find(|c: char| !(c.is_ascii_digit() || c == ';'))
                .ok_or("an unfinished CSI")?;
            if !matches!(csi.as_bytes()[end], b'm' | b'H') {
                return Err(format!("a foreign CSI: {:?}", &csi[..=end]));
            }
            rest = &csi[end + 1..];
        } else if let Some(osc) = sequence.strip_prefix("]8;;") {
            let end = osc.find("\u{1b}\\").ok_or("an unfinished OSC 8")?;
            let target = &osc[..end];
            // Checked here independently of `clickable` too, so a broken
            // `clickable` cannot hide itself.
            let printable = target.bytes().all(|b| b.is_ascii_graphic());
            let scheme = ["https://", "http://", "mailto:"].iter().any(|s| {
                target
                    .get(..s.len())
                    .is_some_and(|head| head.eq_ignore_ascii_case(s))
            });
            if !(target.is_empty() || (printable && scheme && clickable(target))) {
                return Err(format!("a link to {target:?}"));
            }
            rest = &osc[end + 2..];
        } else {
            let shown: String = sequence.chars().take(8).collect();
            return Err(format!("a foreign escape: {shown:?}"));
        }
    }
    if rest.contains(is_forbidden) {
        return Err(format!("a control or BiDi character in text: {rest:?}"));
    }
    Ok(())
}

/// Real terminal sequences, whole and cut: bracketed paste markers, SGR
/// mouse reports, theme replies (OSC 11, mode 2031), keys, a lone ESC, a
/// C1 CSI, and BiDi and C0 bytes as a paste could carry them.
const TERMINAL_PIECES: &[&[u8]] = &[
    b"\x1b[200~",
    b"\x1b[201~",
    b"\x1b[20",
    b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\",
    b"\x1b]11;rgb:0000/0000/0000\x07",
    b"\x1b]11;rgb:",
    b"\x1b[?997;1n",
    b"\x1b[?997;2n",
    b"\x1b[<0;10;5M",
    b"\x1b[<64;1;1m",
    b"\x1b[<35;65535;65535M",
    b"\x1b[A",
    b"\x1b[1;2D",
    b"\x1b[15~",
    b"\x1bOA",
    b"\x1b",
    b"\xc2\x9b2J",
    b"\xe2\x80\xae",
    b"\x07\x08\x0d\x0a\x09",
    b"\xff\xfe",
];

/// Terminal input: real sequences mixed with any bytes.
fn terminal_input() -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(
        prop_oneof![
            2 => select(TERMINAL_PIECES).prop_map(<[u8]>::to_vec),
            1 => prop::collection::vec(any::<u8>(), 0..16),
        ],
        0..32,
    )
    .prop_map(|pieces| pieces.concat())
}

#[test]
fn the_frame_check_catches_foreign_sequences() {
    // The checker itself: Crystal's own frame passes, anything else fails.
    assert!(only_crystals_sequences(b"\x1b[0m\x1b[1;1Hab\x1b[0;1;31mc\x1b[0m").is_ok());
    assert!(only_crystals_sequences(b"\x1b]8;;https://e.org\x1b\\x\x1b]8;;\x1b\\").is_ok());
    for bad in [
        &b"\x1b[2J"[..],
        b"\x1b]52;c;x\x07",
        b"\x1b]8;;javascript:x\x1b\\",
        b"a\x07b",
        "a\u{202E}b".as_bytes(),
        "a\u{9b}b".as_bytes(),
        b"\x1bP",
    ] {
        assert!(only_crystals_sequences(bad).is_err(), "{bad:?}");
    }
}

proptest! {
    /// Note text to the terminal: rendered at any width, as Markdown or
    /// plain text, drawn and written as a frame, a hostile note reaches
    /// the terminal as text and Crystal's own sequences only.
    #[test]
    fn notes_reach_the_terminal_as_text_only(
        note in hostile_note(),
        width in 1u16..100,
        markdown: bool,
        indent: bool,
    ) {
        let kind = if markdown { Kind::Markdown } else { Kind::Plain };
        let page = render(&note, kind, width, indent);
        let height = u16::try_from(page.line_count().clamp(1, 60)).unwrap();
        let mut grid = Grid::new(width, height);
        let area = grid.area();
        page.draw(&mut grid, area, 0);
        let mut bytes = Vec::new();
        draw(&Grid::new(width, height), &grid, &mut FrameWriter::new(&mut bytes)).unwrap();
        if let Err(found) = only_crystals_sequences(&bytes) {
            prop_assert!(false, "{found}");
        }
    }

    /// Terminal input to keys: any bytes, split into two reads anywhere,
    /// decode without a panic, and no paste keeps a control or BiDi
    /// character but line breaks and tabs.
    #[test]
    fn terminal_input_decodes_to_safe_keys(input in terminal_input(), cut: usize) {
        let cut = cut % (input.len() + 1);
        let mut decoder = Decoder::new();
        let mut keys = Vec::new();
        decoder.feed(&input[..cut], false, &mut keys);
        decoder.feed(&input[cut..], true, &mut keys);
        for key in &keys {
            if let Key::Paste { text, .. } = key {
                prop_assert!(
                    !text.contains(|c: char| c != '\n' && c != '\t' && is_forbidden(c)),
                    "a paste kept a control or BiDi character"
                );
            }
        }
    }

    /// Decrypted vault bytes: whatever authenticated bytes a broken or
    /// hostile Crystal wrote, unpadding and decoding refuse them with an
    /// error, never a panic.
    #[test]
    fn vault_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
        let _ = crate::storage::vault::padme::unpad(&bytes);
        let _ = crate::storage::vault::codec::decode(&bytes);
    }
}
