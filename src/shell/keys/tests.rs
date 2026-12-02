//! Tests of `shell::keys` (`super`), in a file of their own so
//! the code file stays short (step AR10).

use super::*;

fn keys(chunks: &[&[u8]]) -> Vec<Key> {
    let mut decoder = Decoder::new();
    let mut out = Vec::new();
    for chunk in chunks {
        decoder.feed(chunk, true, &mut out);
    }
    out
}

/// Like `keys`, but every read except the last filled the buffer.
fn keys_in_full_reads(chunks: &[&[u8]]) -> Vec<Key> {
    let mut decoder = Decoder::new();
    let mut out = Vec::new();
    for (i, chunk) in chunks.iter().enumerate() {
        decoder.feed(chunk, i + 1 == chunks.len(), &mut out);
    }
    out
}

fn text(key: &Key) -> Option<String> {
    match key {
        Key::Char(c) => Some(c.to_string()),
        Key::Paste { text, .. } => Some(text.as_str().to_owned()),
        _ => None,
    }
}

#[test]
fn plain_and_control_keys() {
    let got = keys(&[b"ab\r\t\x7f\x03\x04"]);
    assert_eq!(
        got,
        [
            Key::Char('a'),
            Key::Char('b'),
            Key::Enter,
            Key::Tab,
            Key::Backspace,
            Key::Ctrl('c'),
            Key::Ctrl('d')
        ]
    );
}

#[test]
fn special_keys() {
    let cases: [(&[u8], Key); 22] = [
        (b"\x1b[A", Key::Up),
        (b"\x1b[B", Key::Down),
        (b"\x1b[C", Key::Right),
        (b"\x1b[D", Key::Left),
        (b"\x1bOH", Key::Home),
        (b"\x1b[F", Key::End),
        (b"\x1b[1~", Key::Home),
        (b"\x1b[4~", Key::End),
        (b"\x1b[3~", Key::Delete),
        (b"\x1b[5~", Key::PageUp),
        (b"\x1b[6~", Key::PageDown),
        (b"\x1b[1;5C", Key::Right),
        (b"\x1b", Key::Esc),
        (b"\x1b[7~", Key::Home),
        (b"\x1b[Z", Key::BackTab),
        (b"\x1b[1;2D", Key::ShiftLeft),
        (b"\x1b[1;2C", Key::ShiftRight),
        (b"\x1b[1;2A", Key::ShiftUp),
        (b"\x1b[1;2B", Key::ShiftDown),
        (b"\x1b[1;2H", Key::ShiftHome),
        (b"\x1b[1;2F", Key::ShiftEnd),
        (b"\x1b[1;6C", Key::Right),
    ];
    for key in [Key::ShiftLeft, Key::ShiftHome, Key::Char('x')] {
        let plain = matches!(key, Key::Char(_));
        assert_eq!(key.without_shift() == Key::Char('x'), plain);
    }
    for (bytes, key) in cases {
        assert_eq!(keys(&[bytes]), [key], "{bytes:?}");
    }
}

#[test]
fn split_sequences_and_characters() {
    assert_eq!(keys(&[b"\x1b[", b"3~"]), [Key::Delete]);
    assert_eq!(keys(&[b"\xe6\x97", b"\xa5"]), [Key::Char('日')]);
    assert_eq!(keys(&[b"\x1b[1;", b"5D"]), [Key::Left]);
}

#[test]
fn unknown_input_is_dropped() {
    assert_eq!(keys(&[b"\x1b[99z", b"x"]), [Key::Char('x')]);
    assert_eq!(keys(&[b"\x1bx", b"y"]), [Key::Char('y')]);
    assert_eq!(keys(&[b"\xff", b"z"]), [Key::Char('z')]);
    // An endless sequence is cut off, never kept growing.
    let long = [b"\x1b[".as_slice(), &[b'1'; 100], b"A"].concat();
    let got = keys(&[&long, b"q"]);
    assert_eq!(got.last(), Some(&Key::Char('q')));
}

// A paste arrives whole, as text: its escape sequences and newlines
// are not keys, even split across reads.
#[test]
fn bracketed_paste() {
    let got = keys(&[b"x\x1b[200~line one\nline \x1b[2Jtwo\x1b[2", b"01~y"]);
    assert_eq!(got.len(), 3);
    assert_eq!(text(&got[0]).as_deref(), Some("x"));
    assert_eq!(text(&got[1]).as_deref(), Some("line one\nline [2Jtwo"));
    assert_eq!(text(&got[2]).as_deref(), Some("y"));
}

// Line breaks arrive as `\n` whatever the terminal sent; tabs stay;
// invalid UTF-8 becomes U+FFFD. The shell flattens it all to one line.
#[test]
fn paste_keeps_line_breaks_and_tabs() {
    let got = keys(&[b"\x1b[200~a\r\nb\rc\nd\te\xffz\x1b[201~"]);
    let pasted = text(&got[0]).unwrap();
    assert_eq!(pasted, "a\nb\nc\nd\te\u{fffd}z");
    assert_eq!(one_line(&pasted).as_str(), "a b c d e\u{fffd}z");
    // The broken byte makes it a cleaned paste.
    assert!(cleaned(&got[0]));
}

fn cleaned(key: &Key) -> bool {
    match key {
        Key::Paste { cleaned, .. } => *cleaned,
        other => panic!("not a paste: {other:?}"),
    }
}

// Each kind of cleaning alone marks a paste as cleaned: a C0 control,
// ESC (what follows it is kept as text), a C1 control, a BiDi override
// and broken bytes. Line breaks, tabs and other text do not.
#[test]
fn cleaned_pastes_are_marked() {
    let got = keys(&[
        b"\x1b[200~a\x07b\x1b[2Jc\xe2\x80\xaed\xc2\x9b",
        b"x\xff\xfee\xc3f\x1b[201~",
    ]);
    assert_eq!(text(&got[0]).unwrap(), "ab[2Jcdx\u{fffd}\u{fffd}e\u{fffd}f");
    assert!(cleaned(&got[0]));
    for one in [&b"\x07"[..], b"\x1b", b"\xc2\x9b", b"\xe2\x80\xae", b"\xff"] {
        let got = keys(&[b"\x1b[200~a", one, b"b\x1b[201~"]);
        assert!(cleaned(&got[0]), "{one:?}");
    }
    let clean = keys(&[b"\x1b[200~plain\ttext\r\n\xc3\xa9\x1b[201~"]);
    assert!(!cleaned(&clean[0]));
}

#[test]
fn long_pastes_are_cut_at_the_limit_and_say_so() {
    let exact = vec![b'a'; MAX_PASTE];
    let got = keys(&[b"\x1b[200~", &exact, b"\x1b[201~"]);
    assert!(
        matches!(&got[..], [Key::Paste { text, cut: false, .. }] if text.len() == MAX_PASTE),
        "{got:?}"
    );
    // Longer by less than the end marker (which then straddles the
    // buffer's end), and by more, with the marker split across reads:
    // cut to the limit, and the keys after it still arrive.
    for extra in [3, 100] {
        let long = vec![b'b'; MAX_PASTE + extra];
        let got = keys(&[b"\x1b[200~", &long, b"\x1b[20", b"1~z"]);
        assert!(
            matches!(
                &got[..],
                [Key::Paste { text, cut: true, .. }, Key::Char('z')] if text.len() == MAX_PASTE
            ),
            "{extra}: {got:?}"
        );
    }
}

fn mouse(event: MouseEvent, column: u16, row: u16) -> Key {
    Key::Mouse { event, column, row }
}

#[test]
fn mouse_reports() {
    use MouseEvent::*;
    let cases: [(&[u8], MouseEvent, u16, u16); 8] = [
        (b"\x1b[<0;1;1M", Press, 0, 0),
        (b"\x1b[<32;10;3M", Drag, 9, 2),
        (b"\x1b[<0;10;3m", Release, 9, 2),
        (b"\x1b[<64;5;7M", WheelUp, 4, 6),
        (b"\x1b[<65;5;7M", WheelDown, 4, 6),
        (b"\x1b[<35;8;2M", Move, 7, 1),
        (b"\x1b[<2;4;9M", RightPress, 3, 8),
        (b"\x1b[<0;65535;65535M", Press, 65534, 65534),
    ];
    for (bytes, event, column, row) in cases {
        assert_eq!(keys(&[bytes]), [mouse(event, column, row)], "{bytes:?}");
        // Split anywhere by a full read: the same key.
        for at in 1..bytes.len() {
            let got = keys_in_full_reads(&[&bytes[..at], &bytes[at..]]);
            assert_eq!(got, [mouse(event, column, row)], "{bytes:?} at {at}");
        }
    }
}

/// No part of a refused report is ever taken as typed text: the `a`
/// after it is the only key.
#[test]
fn refused_mouse_reports_leave_nothing() {
    let refused: [&[u8]; 22] = [
        b"\x1b[<1;1;1M",      // middle button
        b"\x1b[<2;1;1m",      // right button released
        b"\x1b[<34;1;1M",     // dragged with the right button
        b"\x1b[<6;1;1M",      // right button with Shift
        b"\x1b[<18;1;1M",     // right button with Ctrl
        b"\x1b[<3;1;1M",      // no button
        b"\x1b[<4;1;1M",      // Shift
        b"\x1b[<8;1;1M",      // Alt
        b"\x1b[<16;1;1M",     // Ctrl
        b"\x1b[<35;1;1m",     // a release while moving, no button
        b"\x1b[<39;1;1M",     // moved with Shift, no button
        b"\x1b[<51;1;1M",     // moved with Ctrl, no button
        b"\x1b[<32;1;1m",     // a release that moved
        b"\x1b[<0;0;1M",      // column 0
        b"\x1b[<0;1;0M",      // row 0
        b"\x1b[<0;65536;1M",  // past u16
        b"\x1b[<0;123456;1M", // 6 digits
        b"\x1b[<0;1M",        // a field missing
        b"\x1b[<0;1;1;1M",    // a field too many
        b"\x1b[<0;;1M",       // an empty field
        b"\x1b[<0;1;1X",      // another final byte
        b"\x1b[<0;1:1M",      // not a digit
    ];
    for bytes in refused {
        assert_eq!(keys(&[bytes, b"a"]), [Key::Char('a')], "{bytes:?}");
    }
}

/// Sequences not known here, and CSI sequences too long to keep,
/// are dropped whole: the `a` after them is the only key.
#[test]
fn unknown_and_long_sequences_leave_nothing() {
    let long = format!("\x1b[{}m", "1;".repeat(40));
    let dropped: [&[u8]; 5] = [
        b"\x1b[?25h",
        b"\x1b[1:2A",
        b"\x1b[ q",
        b"\x1b[>0;1;2c",
        long.as_bytes(),
    ];
    for bytes in dropped {
        assert_eq!(keys(&[bytes, b"a"]), [Key::Char('a')], "{bytes:?}");
        // Split anywhere by a full read: the same.
        for at in 1..bytes.len() {
            let got = keys_in_full_reads(&[&bytes[..at], &bytes[at..], b"a"]);
            assert_eq!(got, [Key::Char('a')], "{bytes:?} at {at}");
        }
    }
}

/// A sequence, or a character, broken off by the ESC of the next
/// sequence: the next one is still read and nothing is typed. ESC ESC
/// (Alt and Esc) is still dropped.
#[test]
fn a_broken_sequence_ends_at_the_next_escape() {
    let cases: [(&[u8], Key); 4] = [
        (b"\x1b[1\x1b[A", Key::Up),
        (b"\x1bO\x1b[B", Key::Down),
        (b"\xe2\x1b[C", Key::Right),
        (b"\x1b[<0;1\x1b[D", Key::Left),
    ];
    for (bytes, key) in cases {
        assert_eq!(keys(&[bytes, b"a"]), [key, Key::Char('a')], "{bytes:?}");
        // Split anywhere by a full read: the same.
        for at in 1..bytes.len() {
            let got = keys_in_full_reads(&[&bytes[..at], &bytes[at..], b"a"]);
            assert_eq!(got.len(), 2, "{bytes:?} at {at}");
        }
    }
    assert_eq!(keys(&[b"\x1b\x1ba"]), [Key::Char('a')]);
    // Broken off by a lone ESC at the end of a whole read: Esc.
    assert_eq!(keys(&[b"\x1b[1\x1b"]), [Key::Esc]);
}

/// A sequence too long to keep, cut short by the next one: the next
/// one is still read.
#[test]
fn a_skipped_sequence_ends_at_the_next_escape() {
    let long = format!("\x1b[{}\x1b[A", "1;".repeat(40));
    assert_eq!(keys(&[long.as_bytes(), b"a"]), [Key::Up, Key::Char('a')]);
}

/// A lone ESC ends a whole read as Esc; at the end of a full read it
/// waits, and a lone ESC then is Esc after the next whole read.
#[test]
fn esc_at_the_end_of_a_full_read_waits() {
    assert_eq!(keys(&[b"\x1b"]), [Key::Esc]);
    assert_eq!(keys_in_full_reads(&[b"\x1b", b"[A"]), [Key::Up]);
    assert_eq!(
        keys_in_full_reads(&[b"a\x1b", b""]),
        [Key::Char('a'), Key::Esc]
    );
}

#[test]
fn a_mouse_report_inside_a_paste_is_text() {
    let got = keys(&[b"\x1b[200~x\x1b[<0;1;1My\x1b[201~"]);
    assert_eq!(got.len(), 1);
    assert!(matches!(&got[0], Key::Paste { .. }));
    // The ESC is dropped by the cleaning, the rest stays text.
    assert_eq!(text(&got[0]).unwrap(), "x[<0;1;1My");
}

proptest::proptest! {
    // Reports of any shape, split anywhere: at most one `Mouse` key
    // and nothing else, never text.
    #[test]
    fn mouse_reports_never_become_text(
        button in 0u16..300,
        column in "[0-9]{0,7}",
        row in "[0-9]{0,7}",
        last in proptest::sample::select(vec![b'M', b'm', b'X']),
        at in 0usize..32,
    ) {
        let mut bytes = format!("\x1b[<{button};{column};{row}").into_bytes();
        bytes.push(last);
        let at = at.min(bytes.len());
        let got = keys_in_full_reads(&[&bytes[..at], &bytes[at..]]);
        proptest::prop_assert!(got.len() <= 1, "{got:?}");
        let only_mouse = got.iter().all(|k| matches!(k, Key::Mouse { .. }));
        proptest::prop_assert!(only_mouse, "{got:?}");
    }

    // Text with nothing to clean (no control or BiDi character but `\n`
    // and `\t`, valid UTF-8) arrives unchanged and is not marked.
    #[test]
    fn clean_pastes_report_nothing(input in proptest::prelude::any::<String>()) {
        let clean: String = input
            .chars()
            .filter(|&c| matches!(c, '\n' | '\t') || !crate::ui::grid::is_forbidden(c))
            .collect();
        let got = keys(&[b"\x1b[200~", clean.as_bytes(), b"\x1b[201~"]);
        proptest::prop_assert_eq!(text(&got[0]).unwrap(), clean);
        proptest::prop_assert!(!cleaned(&got[0]));
    }

    // Any bytes, split into reads anywhere: no panic, and a paste never
    // carries a control or BiDi character other than `\n` and `\t`.
    #[test]
    fn any_input_decodes_safely(
        bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..400),
        cuts in proptest::collection::vec(0usize..400, 0..8),
    ) {
        let mut cuts = cuts;
        cuts.push(bytes.len());
        cuts.sort_unstable();
        let mut decoder = Decoder::new();
        let mut out = Vec::new();
        let mut at = 0;
        for cut in cuts {
            let cut = cut.min(bytes.len());
            if cut > at {
                decoder.feed(&bytes[at..cut], true, &mut out);
                at = cut;
            }
        }
        for key in &out {
            if let Key::Paste { text, .. } = key {
                let hidden = text.contains(|c: char| {
                    c != '\n' && c != '\t' && crate::ui::grid::is_forbidden(c)
                });
                proptest::prop_assert!(!hidden);
                proptest::prop_assert!(text.len() <= MAX_PASTE * 3);
            }
        }
    }
}

/// The background color reply, ended by ST or BEL, split anywhere:
/// `Theme`, light or dark by its luminance. Other OSC strings, broken
/// or too long ones, are dropped whole; the `a` after them is typed.
#[test]
fn background_replies_are_themes_and_other_osc_is_dropped() {
    let replies: [(&[u8], bool); 5] = [
        (b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\", true),
        (b"\x1b]11;rgb:fafa/fafa/fafa\x07", true),
        (b"\x1b]11;rgb:1e1e/1e1e/1e1e\x1b\\", false),
        (b"\x1b]11;rgb:f/f/f\x07", true),
        // Bright blue is dark: luminance, not the brightest channel.
        (b"\x1b]11;rgb:0000/0000/ffff\x1b\\", false),
    ];
    for (bytes, light) in replies {
        let want = [Key::Theme { light }, Key::Char('a')];
        assert_eq!(keys(&[bytes, b"a"]), want, "{bytes:?}");
        for at in 1..bytes.len() {
            let got = keys_in_full_reads(&[&bytes[..at], &bytes[at..], b"a"]);
            assert_eq!(got, want, "{bytes:?} at {at}");
        }
    }
    let long = format!("\x1b]11;rgb:{}\x1b\\", "f/".repeat(30));
    let dropped: [&[u8]; 7] = [
        b"\x1b]10;rgb:ffff/ffff/ffff\x1b\\",
        b"\x1b]11;rgb:ffff/ffff\x07",
        b"\x1b]11;rgb:fffff/0/0\x07",
        b"\x1b]11;rgb:g/0/0\x07",
        b"\x1b]11;rgba:f/f/f/f\x07",
        b"\x1b]11;rgb:f/f/f\x01\x07",
        long.as_bytes(),
    ];
    for bytes in dropped {
        assert_eq!(keys(&[bytes, b"a"]), [Key::Char('a')], "{bytes:?}");
    }
    // Broken off by the next sequence: that one is still read.
    assert_eq!(keys(&[b"\x1b]11;rgb:f\x1b[A"]), [Key::Up]);
    // The theme reports of mode 2031; other `?` reports are dropped.
    let reports: [(&[u8], &[Key]); 4] = [
        (
            b"\x1b[?997;1na",
            &[Key::Theme { light: false }, Key::Char('a')],
        ),
        (
            b"\x1b[?997;2na",
            &[Key::Theme { light: true }, Key::Char('a')],
        ),
        (b"\x1b[?997;3na", &[Key::Char('a')]),
        (b"\x1b[?996na", &[Key::Char('a')]),
    ];
    for (bytes, want) in reports {
        assert_eq!(keys(&[bytes]), want, "{bytes:?}");
    }
    // Alt+] alone, then typing: the keys are typed.
    assert_eq!(keys(&[b"\x1b]", b"ab"]), [Key::Char('a'), Key::Char('b')]);
}

#[test]
fn debug_never_shows_text() {
    let shown = format!("{:?}", keys(&[b"h", b"\x1b[200~hunter2\x1b[201~"]));
    assert!(
        !shown.contains('h') || !shown.contains("hunter2"),
        "{shown}"
    );
    assert!(!shown.contains("hunter2"));
}
