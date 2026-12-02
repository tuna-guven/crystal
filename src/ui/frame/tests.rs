//! Tests of `ui::frame` (`super`), in a file of their own so
//! the code file stays short (step AR10).

use super::*;

/// A grid with `lines` written from the top left.
fn grid(width: u16, height: u16, lines: &[&str]) -> Grid {
    let mut grid = Grid::new(width, height);
    for (y, line) in (0u16..).zip(lines) {
        grid.put_str(0, y, line, Style::PLAIN, width);
    }
    grid
}

/// The bytes `draw` writes for `shown` to `next`.
fn frame(shown: &Grid, next: &Grid) -> Vec<u8> {
    let mut bytes = Vec::new();
    draw(shown, next, &mut FrameWriter::new(&mut bytes)).unwrap();
    bytes
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[test]
fn unchanged_grid_writes_only_resets() {
    let a = grid(3, 2, &["abc", "def"]);
    let b = grid(3, 2, &["abc", "def"]);
    assert_eq!(text(&frame(&a, &b)), "\x1b[0m\x1b[0m");
}

#[test]
fn writes_changed_cells_with_one_move_per_run() {
    let shown = Grid::new(5, 2);
    let next = grid(5, 2, &["ab", "   cd"]);
    assert_eq!(
        text(&frame(&shown, &next)),
        "\x1b[0m\x1b[1;1Hab\x1b[2;4Hcd\x1b[0m"
    );
}

#[test]
fn styles_change_only_when_needed() {
    let shown = Grid::new(4, 1);
    let mut next = Grid::new(4, 1);
    let bold_red = Style::PLAIN
        .fg(Color::Red)
        .bg(Color::Indexed(236))
        .mods(Mods::BOLD | Mods::UNDERLINED);
    next.put_str(0, 0, "ab", bold_red, 2);
    next.put_str(2, 0, "c", Style::PLAIN.fg(Color::Indexed(7)), 1);
    assert_eq!(
        text(&frame(&shown, &next)),
        "\x1b[0m\x1b[1;1H\x1b[0;1;4;31;48;5;236mab\x1b[0;38;5;7mc\x1b[0m"
    );
}

#[test]
fn every_attribute_has_its_code() {
    let cases = [
        (Mods::BOLD, 1),
        (Mods::DIM, 2),
        (Mods::ITALIC, 3),
        (Mods::UNDERLINED, 4),
        (Mods::REVERSED, 7),
        (Mods::CROSSED_OUT, 9),
    ];
    for (mods, code) in cases {
        let mut next = Grid::new(1, 1);
        next.put_str(0, 0, "x", Style::PLAIN.mods(mods), 1);
        let expected = format!("\x1b[0m\x1b[1;1H\x1b[0;{code}mx\x1b[0m");
        assert_eq!(text(&frame(&Grid::new(1, 1), &next)), expected);
    }
}

#[test]
fn every_named_color_has_its_code() {
    let cases = [
        (Color::Red, 31),
        (Color::Green, 32),
        (Color::Yellow, 33),
        (Color::Blue, 34),
        (Color::Magenta, 35),
        (Color::Cyan, 36),
    ];
    for (color, code) in cases {
        let mut next = Grid::new(1, 1);
        next.put_str(0, 0, "x", Style::PLAIN.fg(color).bg(color), 1);
        let expected = format!("\x1b[0m\x1b[1;1H\x1b[0;{code};{}mx\x1b[0m", code + 10);
        assert_eq!(text(&frame(&Grid::new(1, 1), &next)), expected, "{color:?}");
    }
}

#[test]
fn wide_characters_take_two_columns() {
    let next = grid(4, 1, &["日x"]);
    // One move: after the wide grapheme the cursor is at column 2,
    // where `x` goes.
    assert_eq!(
        text(&frame(&Grid::new(4, 1), &next)),
        "\x1b[0m\x1b[1;1H日x\x1b[0m"
    );
}

#[test]
fn last_column_forces_a_move() {
    let next = grid(2, 2, &["ab", "cd"]);
    assert_eq!(
        text(&frame(&Grid::new(2, 2), &next)),
        "\x1b[0m\x1b[1;1Hab\x1b[2;1Hcd\x1b[0m"
    );
}

#[test]
fn different_sizes_are_drawn_whole() {
    let next = grid(2, 1, &["ab"]);
    assert_eq!(
        text(&frame(&Grid::new(5, 5), &next)),
        "\x1b[0m\x1b[1;1Hab\x1b[0m"
    );
}

#[test]
fn escape_sequences_in_text_arrive_inert() {
    // ESC, CSI as C1, OSC 52 and OSC 8, BEL, a BiDi override: the only
    // ESC bytes written are Crystal's own (reset, move, reset).
    let hostile = "a\u{1b}[2J\u{9b}31m\u{1b}]52;c;aGk=\u{7}\u{1b}]8;;x\u{1b}\\\u{202E}z";
    let next = grid(60, 1, &[hostile]);
    let bytes = frame(&Grid::new(60, 1), &next);
    assert_eq!(bytes.iter().filter(|&&b| b == 0x1b).count(), 3);
    let shown = text(&bytes);
    assert!(
        !shown.contains(|c| c != '\u{1b}' && is_forbidden(c)),
        "{shown:?}"
    );
    assert!(shown.contains("a?[2J?31m"), "{shown:?}");
}

/// A grid with `text` on its one row and `link` set on columns
/// `from..to`.
fn linked(text: &str, target: &str, from: u16, to: u16) -> Grid {
    let mut g = grid(8, 1, &[text]);
    let link = g.add_link(target);
    g.set_link(from, 0, to - from, link);
    g
}

#[test]
fn links_open_where_they_start_and_close_where_they_end() {
    let next = linked("a link b", "https://e.org/x", 2, 6);
    assert_eq!(
        text(&frame(&Grid::new(8, 1), &next)),
        // Spaces already on the blank screen are skipped.
        "\x1b[0m\x1b[1;1Ha\x1b[1;3H\x1b]8;;https://e.org/x\x1b\\link\
             \x1b[1;8H\x1b]8;;\x1b\\b\x1b[0m"
    );
    // A link at the end of the frame is closed before it ends.
    let next = linked("a link", "mailto:m@e.org", 2, 6);
    assert!(
        text(&frame(&Grid::new(8, 1), &next))
            .ends_with("\x1b]8;;mailto:m@e.org\x1b\\link\x1b]8;;\x1b\\\x1b[0m")
    );
    // Two links side by side: the first closes, the second opens.
    let mut next = grid(8, 1, &["abcd"]);
    let (a, b) = (
        next.add_link("https://a.org"),
        next.add_link("https://b.org"),
    );
    next.set_link(0, 0, 2, a);
    next.set_link(2, 0, 2, b);
    assert_eq!(
        text(&frame(&Grid::new(8, 1), &next)),
        "\x1b[0m\x1b[1;1H\x1b]8;;https://a.org\x1b\\ab\x1b]8;;\x1b\\\
             \x1b]8;;https://b.org\x1b\\cd\x1b]8;;\x1b\\\x1b[0m"
    );
}

/// A target the grid should never hold (forced in here) is not
/// written: its cells are plain text.
#[test]
fn unsafe_link_target_is_not_written() {
    for target in [
        "https://e.org/\u{1b}\\",
        "file:///etc/passwd",
        "https://e.org/\u{7}x",
    ] {
        let mut next = grid(4, 1, &["link"]);
        let link = next.push_link_raw_for_test(target);
        next.set_link(0, 0, 4, link);
        assert_eq!(
            text(&frame(&Grid::new(4, 1), &next)),
            "\x1b[0m\x1b[1;1Hlink\x1b[0m",
            "{target:?}"
        );
    }
}

proptest::proptest! {
    // Whatever the targets and wherever they are set, every OSC 8 the
    // frame writes carries a clickable target or none, opens and
    // closes alternate, and the frame ends with none open.
    #[test]
    fn written_links_are_always_safe_and_closed(
        targets in proptest::collection::vec(
            proptest::prop_oneof![
                proptest::prelude::any::<String>(),
                "https://[a-z]{1,8}\\.org/[ -~]{0,12}",
            ],
            1..5,
        ),
        raw in proptest::prelude::any::<bool>(),
        spans in proptest::collection::vec((0u16..12, 0u16..3, 0u16..6, 0usize..5), 0..8),
    ) {
        let mut next = grid(12, 3, &["0123456789ab", "cdefghijklmn", "opqrstuvwxyz"]);
        let links: Vec<u16> = targets
            .iter()
            .map(|t| if raw { next.push_link_raw_for_test(t) } else { next.add_link(t) })
            .collect();
        for (x, y, len, which) in spans {
            next.set_link(x, y, len, links[which % links.len()]);
        }
        let bytes = frame(&Grid::new(12, 3), &next);
        let mut rest = &bytes[..];
        let mut open = false;
        while let Some(at) = rest.windows(LINK_START.len()).position(|w| w == LINK_START) {
            let after = &rest[at + LINK_START.len()..];
            let end = after.windows(2).position(|w| w == LINK_END).unwrap();
            let target = std::str::from_utf8(&after[..end]).unwrap();
            if target.is_empty() {
                proptest::prop_assert!(open, "a close without an open");
            } else {
                proptest::prop_assert!(!open, "an open inside an open");
                proptest::prop_assert!(clickable(target), "{target:?}");
            }
            open = !target.is_empty();
            rest = &after[end + 2..];
        }
        proptest::prop_assert!(!open, "left open");
    }
}

#[test]
fn forbidden_symbol_in_a_cell_is_replaced_at_its_width() {
    // put_str never stores one; a cell is forced here to test the
    // last line of defence.
    let mut next = Grid::new(4, 1);
    next.put_raw_for_test(0, 0, "\u{1b}", 2);
    next.put_str(2, 0, "z", Style::PLAIN, 1);
    assert_eq!(
        text(&frame(&Grid::new(4, 1), &next)),
        "\x1b[0m\x1b[1;1H? z\x1b[0m"
    );
}

#[test]
fn output_larger_than_a_chunk_arrives_whole() {
    let line = "x".repeat(200);
    let next = grid(200, 60, &vec![line.as_str(); 60]);
    let bytes = frame(&Grid::new(200, 60), &next);
    assert!(bytes.len() > CHUNK);
    assert_eq!(bytes.iter().filter(|&&b| b == b'x').count(), 200 * 60);
    assert!(bytes.ends_with(RESET_STYLE));
}

#[test]
fn writer_wipes_its_chunk_after_each_flush() {
    let mut bytes = Vec::new();
    let mut out = FrameWriter::new(&mut bytes);
    out.write_all(b"secret note text").unwrap();
    out.flush().unwrap();
    assert!(out.chunk.iter().all(|&b| b == 0));
    drop(out);
    assert_eq!(bytes, b"secret note text");
}

/// A terminal that refuses writes.
struct Broken;

impl Write for Broken {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::BrokenPipe.into())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn failed_write_still_wipes_the_chunk() {
    let mut out = FrameWriter::new(Broken);
    out.write_all(b"secret note text").unwrap();
    assert!(out.flush().is_err());
    assert!(out.chunk.iter().all(|&b| b == 0));
    assert_eq!(out.len, 0);
}

/// On a light background the fixed dark colors are written light;
/// the terminal's own colors and the grid are left as they are.
#[test]
fn light_backgrounds_swap_the_fixed_colors() {
    let shown = Grid::new(4, 1);
    let mut next = Grid::new(4, 1);
    let code = Style::PLAIN.fg(Color::Yellow).bg(Color::Indexed(236));
    next.put_str(0, 0, "c", code, 1);
    next.put_str(1, 0, "r", Style::PLAIN.fg(Color::Red), 1);
    next.put_str(2, 0, "q", Style::PLAIN.fg(Color::Indexed(61)), 1);
    let written = |light: bool| {
        let mut bytes = Vec::new();
        draw(
            &shown,
            &next,
            &mut FrameWriter::new(&mut bytes).light(light),
        )
        .unwrap();
        text(&bytes)
    };
    assert_eq!(
        written(false),
        "\x1b[0m\x1b[1;1H\x1b[0;33;48;5;236mc\x1b[0;31mr\x1b[0;38;5;61mq\x1b[0m"
    );
    assert_eq!(
        written(true),
        "\x1b[0m\x1b[1;1H\x1b[0;33;48;5;230mc\x1b[0;31mr\x1b[0;38;5;101mq\x1b[0m"
    );
    assert_eq!(next.cell(0, 0).unwrap().style(), code);
}

/// Every callout tint (CB2) turns pale in light themes, each its own
/// shade, none the light code box's, selection's or highlight's, so
/// those still stand out inside a callout.
#[test]
fn callout_tints_turn_pale() {
    let taken = [236, 60, 58].map(|i| for_light(Color::Indexed(i)));
    let mut pale: Vec<Color> = Vec::new();
    for (name, _, _) in crate::md::callout::TYPES {
        let tint = crate::md::callout::look(name).tint();
        let light = for_light(tint);
        assert_ne!(light, tint, "{name}");
        assert!(!taken.contains(&light), "{name}");
        if !pale.contains(&light) {
            pale.push(light);
        }
    }
    assert_eq!(pale.len(), 8, "{pale:?}");
}
