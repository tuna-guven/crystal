//! Tests of `editor` (`super`), in a file of their own so
//! the code file stays short (step AR10).

use std::time::{Duration, Instant};

use proptest::prelude::*;
use unicode_segmentation::UnicodeSegmentation;
use zeroize::Zeroizing;

use super::*;
use crate::screens::shell::keys::{Key, MouseEvent};
use crate::ui::clipboard::Clipboard;

pub(super) fn editor(text: &str) -> (Editor, Clipboard) {
    (Editor::new(text).unwrap(), Clipboard::default())
}

pub(super) fn typed(ed: &mut Editor, clip: &mut Clipboard, text: &str) {
    for c in text.chars() {
        ed.key(Key::Char(c), clip);
    }
}

pub(super) fn keys(ed: &mut Editor, clip: &mut Clipboard, keys: impl IntoIterator<Item = Key>) {
    for key in keys {
        ed.key(key, clip);
    }
}

pub(super) fn selected(ed: &Editor) -> &str {
    ed.selection().map_or("", |r| &ed.text()[r])
}

/// A task's box (MD21): toggled, that one byte, as an undo step of
/// its own, the cursor where it was; nothing elsewhere or in a plain
/// text note.
#[test]
fn task_boxes_toggle_and_undo() {
    let mut clip = Clipboard::default();
    let mut ed = Editor::new("- [ ] a\n- [X] b").unwrap();
    ed.jump_to(7);
    assert!(ed.toggle_task(3));
    assert_eq!(
        (ed.text(), ed.cursor(), ed.is_dirty()),
        ("- [x] a\n- [X] b", 7, true)
    );
    assert!(ed.toggle_task(11));
    assert_eq!(ed.text(), "- [x] a\n- [ ] b");
    assert!(!ed.toggle_task(2) && !ed.toggle_task(0));
    ed.key(Key::Ctrl('z'), &mut clip);
    assert_eq!(ed.text(), "- [x] a\n- [X] b");
    ed.key(Key::Ctrl('z'), &mut clip);
    assert_eq!(ed.text(), "- [ ] a\n- [X] b");
    ed.set_note(None, false);
    assert!(!ed.toggle_task(3));
}

#[test]
fn a_run_of_typing_undoes_as_one_step() {
    let (mut ed, mut clip) = editor("");
    typed(&mut ed, &mut clip, "hello");
    keys(&mut ed, &mut clip, [Key::Enter, Key::Backspace]);
    assert_eq!(ed.text(), "hello");
    ed.key(Key::Left, &mut clip);
    typed(&mut ed, &mut clip, "!");
    assert_eq!(ed.text(), "hell!o");
    ed.key(Key::Ctrl('z'), &mut clip);
    assert_eq!(ed.text(), "hello");
    ed.key(Key::Ctrl('z'), &mut clip);
    assert_eq!(ed.text(), "");
    ed.key(Key::Ctrl('y'), &mut clip);
    assert_eq!(ed.text(), "hello");
    assert!(ed.is_dirty());
}

#[test]
fn only_ctrl_c_and_ctrl_x_copy() {
    let (mut ed, mut clip) = editor("alpha beta");
    keys(&mut ed, &mut clip, [Key::ShiftEnd, Key::Ctrl('a')]);
    assert_eq!(clip.get(), None, "selecting copies nothing");
    ed.key(Key::Ctrl('c'), &mut clip);
    assert_eq!(clip.get(), Some("alpha beta"));
    keys(
        &mut ed,
        &mut clip,
        [Key::Home, Key::ShiftRight, Key::Ctrl('x')],
    );
    assert_eq!(clip.get(), Some("a"));
    assert_eq!(ed.text(), "lpha beta");
    keys(&mut ed, &mut clip, [Key::End, Key::Ctrl('v')]);
    assert_eq!(ed.text(), "lpha betaa");
    // Pasting replaces the selection, and is one undo step.
    keys(&mut ed, &mut clip, [Key::Ctrl('a'), Key::Ctrl('v')]);
    assert_eq!(ed.text(), "a");
    ed.key(Key::Ctrl('z'), &mut clip);
    assert_eq!(ed.text(), "lpha betaa");
    // Nothing selected: Ctrl+C and Ctrl+X leave the clipboard alone.
    keys(&mut ed, &mut clip, [Key::Ctrl('c'), Key::Ctrl('x')]);
    assert_eq!(clip.get(), Some("a"));
    assert_eq!(ed.text(), "lpha betaa");
}

/// The block menu (decision 0085): a right click opens it where the
/// cursor goes, only in live mode for Markdown; keys choose, and the
/// block goes in as one undo step; a key the menu does not take
/// closes it and acts as always; the mouse chooses too.
#[test]
fn the_block_menu_inserts_blocks() {
    use menu::Hit;
    let (mut ed, mut clip) = editor("a\nb");
    ed.open_menu(0, (1, 1));
    assert!(ed.menu().is_none(), "not live");
    ed.set_live(true);
    ed.set_note(None, false);
    ed.open_menu(0, (1, 1));
    assert!(ed.menu().is_none(), "plain text");
    ed.set_note(None, true);
    ed.open_menu(0, (1, 1));
    assert_eq!(ed.menu().map(|m| m.at), Some((1, 1)));
    assert_eq!(ed.cursor(), 0);
    // Heading ▸ H2: below the line, a blank line around it.
    ed.menu_key(&Key::Right);
    ed.menu_key(&Key::Down);
    assert_eq!(ed.menu_key(&Key::Enter), Some(EditorAction::Stay));
    assert!(ed.menu().is_none());
    assert_eq!((ed.text(), ed.cursor()), ("a\n\n## \n\nb", 6));
    assert!(ed.is_dirty());
    typed(&mut ed, &mut clip, "x");
    ed.key(Key::Ctrl('z'), &mut clip);
    assert_eq!(ed.text(), "a\n\n## \n\nb");
    ed.key(Key::Ctrl('z'), &mut clip);
    assert_eq!(ed.text(), "a\nb", "one undo step");
    // A key the menu passes on closes it and types.
    ed.open_menu(3, (0, 0));
    assert_eq!(ed.cursor(), 3);
    assert_eq!(ed.menu_key(&Key::Char('z')), None);
    assert!(ed.menu().is_none());
    // The mouse: hover Callout, click Warning.
    ed.open_menu(3, (0, 0));
    assert!(ed.menu_mouse(MouseEvent::Move, Some(Hit::Main(3))));
    assert!(ed.menu_mouse(MouseEvent::Press, Some(Hit::Sub(7))));
    assert_eq!(ed.text(), "a\nb\n\n> [!warning]\n> ");
    assert_eq!(ed.cursor(), ed.text().len());
    // A click off it closes it, a right click off it passes.
    ed.open_menu(0, (0, 0));
    assert!(ed.menu_mouse(MouseEvent::Press, None));
    assert!(ed.menu().is_none());
    ed.open_menu(0, (0, 0));
    assert!(!ed.menu_mouse(MouseEvent::RightPress, None));
    assert!(!ed.menu_mouse(MouseEvent::Press, None), "none open");
    // A full note: nothing goes in.
    use crate::storage::vault::codec::MAX_BODY_BYTES;
    let mut full = Editor::new(&"x".repeat(MAX_BODY_BYTES - 1)).unwrap();
    full.set_live(true);
    full.open_menu(0, (0, 0));
    full.menu_key(&Key::Down);
    full.menu_key(&Key::Down);
    // Table: Enter opens the grid, Enter again inserts its 1 × 1.
    full.menu_key(&Key::Enter);
    full.menu_key(&Key::Enter);
    assert_eq!(full.notice(), Some(FULL));
    assert_eq!(full.text().len(), MAX_BODY_BYTES - 1);
}

/// The mouse (decision 0073): a press moves the cursor and drops the
/// selection, a drag after it selects from the press, a release ends
/// that; a drag without a press on the text, or after a press outside
/// it, does nothing; the wheel moves three lines. Each ends a typing
/// run for undo and disarms Ctrl+Q.
#[test]
fn mouse_presses_drags_and_wheels() {
    let (mut ed, mut clip) = editor("one\ntwo\nthree\nfour\nfive");
    ed.mouse(MouseEvent::Drag, Some(6), Instant::now());
    assert_eq!((ed.cursor(), ed.selection()), (0, None), "no press yet");
    ed.mouse(MouseEvent::Press, Some(5), Instant::now());
    ed.mouse(MouseEvent::Drag, Some(9), Instant::now());
    ed.mouse(MouseEvent::Drag, Some(10), Instant::now());
    assert_eq!(selected(&ed), "wo\nth");
    ed.mouse(MouseEvent::Release, Some(10), Instant::now());
    ed.mouse(MouseEvent::Drag, Some(2), Instant::now());
    assert_eq!(selected(&ed), "wo\nth", "released");
    ed.mouse(MouseEvent::Press, None, Instant::now());
    ed.mouse(MouseEvent::Drag, Some(2), Instant::now());
    assert_eq!(selected(&ed), "wo\nth", "pressed outside the text");
    ed.mouse(MouseEvent::Press, Some(1), Instant::now());
    assert_eq!((ed.cursor(), ed.selection()), (1, None));
    // The wheel scrolls the view, never the cursor.
    ed.mouse(MouseEvent::WheelDown, None, Instant::now());
    assert_eq!((ed.cursor(), ed.selection()), (1, None));
    // Past the end, and inside a grapheme: snapped.
    let (mut accent, _) = editor("e\u{301}x");
    accent.mouse(MouseEvent::Press, Some(99), Instant::now());
    assert_eq!(accent.cursor(), 4);
    accent.mouse(MouseEvent::Press, Some(1), Instant::now());
    assert_eq!(accent.cursor(), 3);
    // A typing run ends at a click; Ctrl+Q is disarmed.
    typed(&mut ed, &mut clip, "ab");
    ed.mouse(MouseEvent::Press, Some(0), Instant::now());
    typed(&mut ed, &mut clip, "c");
    keys(&mut ed, &mut clip, [Key::Ctrl('z')]);
    assert!(ed.text().starts_with("oab"), "only the c undone");
    keys(&mut ed, &mut clip, [Key::Ctrl('q')]);
    ed.mouse(MouseEvent::WheelDown, None, Instant::now());
    assert_eq!(
        ed.key(Key::Ctrl('q'), &mut clip),
        EditorAction::SaveAndClose
    );
}

/// A mouse release copies (step S3): after a drag or a double click,
/// the selected text, as written, into Crystal's clipboard with its
/// count; never after a plain click, a Shift+arrow selection or a
/// press off the text; the next key or mouse event drops the count.
#[test]
fn a_mouse_selection_is_copied_on_release() {
    let (mut ed, mut clip) = editor("**bé** two\nthree");
    let now = Instant::now();
    let release = |ed: &mut Editor, clip: &mut Clipboard, at| {
        ed.mouse(MouseEvent::Release, at, now);
        ed.copy_released(clip);
    };
    // A plain click: nothing.
    ed.mouse(MouseEvent::Press, Some(1), now);
    release(&mut ed, &mut clip, Some(1));
    assert_eq!((clip.get(), ed.copied()), (None, None));
    // A drag: the source, markup included.
    ed.mouse(MouseEvent::Press, Some(1), now + MULTI_CLICK);
    ed.mouse(MouseEvent::Drag, Some(9), now + MULTI_CLICK);
    release(&mut ed, &mut clip, Some(9));
    assert_eq!((clip.get(), ed.copied()), (Some("*bé** t"), Some(7)));
    ed.key(Key::Right, &mut clip);
    assert_eq!(ed.copied(), None, "a key drops it");
    // A double click: the word.
    let later = now + MULTI_CLICK * 2;
    ed.mouse(MouseEvent::Press, Some(13), later);
    ed.mouse(MouseEvent::Release, Some(13), later);
    ed.mouse(MouseEvent::Press, Some(13), later);
    ed.mouse(MouseEvent::Release, Some(13), later);
    ed.copy_released(&mut clip);
    assert_eq!((clip.get(), ed.copied()), (Some("three"), Some(5)));
    // Shift+arrows, then a press off the text: nothing copied.
    clip.set("kept");
    keys(&mut ed, &mut clip, [Key::Home, Key::ShiftRight]);
    release(&mut ed, &mut clip, None);
    ed.mouse(MouseEvent::Press, None, later);
    release(&mut ed, &mut clip, None);
    assert_eq!((clip.get(), ed.copied()), (Some("kept"), None));
}

/// A copy reaching across a table's cells takes its rows whole, the
/// header in front: on release and with Ctrl+C; Ctrl+X copies exactly
/// what it removes.
#[test]
fn copies_keep_table_rows_whole() {
    let text = "| a | b |\n|---|---|\n| one | 1 |\n| two | 2 |";
    let whole = "| a | b |\n|---|---|\n| one | 1 |\n| two | 2 |";
    let (mut ed, mut clip) = editor(text);
    let (from, to) = (text.find("ne").unwrap(), text.find("wo").unwrap());
    let now = Instant::now();
    ed.mouse(MouseEvent::Press, Some(from), now);
    ed.mouse(MouseEvent::Drag, Some(to), now);
    ed.mouse(MouseEvent::Release, Some(to), now);
    ed.copy_released(&mut clip);
    assert_eq!(clip.get(), Some(whole));
    assert_eq!(ed.copied(), Some(whole.chars().count()));
    clip.set("");
    keys(&mut ed, &mut clip, [Key::Ctrl('c')]);
    assert_eq!(clip.get(), Some(whole));
    keys(&mut ed, &mut clip, [Key::Ctrl('x')]);
    assert_eq!(clip.get(), Some("ne | 1 |\n| t"));
    assert_eq!(ed.text(), "| a | b |\n|---|---|\n| owo | 2 |");
}

/// Double and triple clicks (decision 0073): a second press at the
/// same place within 400 ms selects the word, a third the line with
/// its break, a fourth is a single click again. A later press, one
/// elsewhere, or a key in between starts over; a drag after a double
/// click changes nothing.
#[test]
fn double_clicks_select_words_and_triple_clicks_lines() {
    let t0 = Instant::now();
    let ms = |n| t0 + Duration::from_millis(n);
    let (mut ed, mut clip) = editor("one two\nthree, four\n");
    let press = |ed: &mut Editor, at, t| ed.mouse(MouseEvent::Press, Some(at), t);
    press(&mut ed, 5, ms(0));
    assert_eq!((ed.cursor(), ed.selection()), (5, None));
    press(&mut ed, 5, ms(100));
    assert_eq!(selected(&ed), "two");
    ed.mouse(MouseEvent::Drag, Some(0), ms(150));
    assert_eq!(selected(&ed), "two", "no drag after a double click");
    press(&mut ed, 5, ms(200));
    assert_eq!(selected(&ed), "one two\n");
    press(&mut ed, 5, ms(300));
    assert_eq!((ed.cursor(), ed.selection()), (5, None), "fourth: single");
    // Too late, elsewhere, or a key between: single clicks.
    press(&mut ed, 5, ms(1000));
    press(&mut ed, 5, ms(1400));
    assert_eq!(ed.selection(), None, "400 ms apart");
    press(&mut ed, 5, ms(2000));
    press(&mut ed, 6, ms(2100));
    assert_eq!((ed.cursor(), ed.selection()), (6, None), "elsewhere");
    press(&mut ed, 6, ms(3000));
    keys(&mut ed, &mut clip, [Key::Esc]);
    press(&mut ed, 6, ms(3100));
    assert_eq!(ed.selection(), None, "a key between");
    // A space run and a punctuation mark are words; past the line's
    // end there is none.
    let double = |ed: &mut Editor, at, t: u64| {
        press(ed, at, ms(t));
        press(ed, at, ms(t + 1));
    };
    double(&mut ed, 3, 5000);
    assert_eq!(selected(&ed), " ");
    double(&mut ed, 13, 6000);
    assert_eq!(selected(&ed), ",");
    double(&mut ed, 7, 7000);
    assert_eq!((ed.cursor(), ed.selection()), (7, None));
    // Typing replaces the word.
    double(&mut ed, 8, 8000);
    typed(&mut ed, &mut clip, "3");
    assert_eq!(ed.text(), "one two\n3, four\n");
    // The last line has no break; `\r\n` is taken whole; accents stay
    // with their letter.
    let (mut ed, _) = editor("ab\r\ncd\ne\u{301}x");
    for t in 0..3 {
        press(&mut ed, 0, ms(t));
    }
    assert_eq!(selected(&ed), "ab\r\n");
    // Byte 8 starts the accent, inside the grapheme `e\u{301}`.
    for t in 10..13 {
        press(&mut ed, 8, ms(t));
    }
    assert_eq!(selected(&ed), "e\u{301}x");
    double(&mut ed, 8, 100);
    assert_eq!(selected(&ed), "e\u{301}x");
    // Not a char boundary (inside the accent's two bytes): ignored.
    press(&mut ed, 4, ms(200));
    press(&mut ed, 9, ms(1000));
    assert_eq!((ed.cursor(), ed.selection()), (4, None));
}

/// Found by the property test: a redo that replaced `a` by `é` put
/// the cursor at a position from before the change, inside the `é`.
#[test]
fn undo_and_redo_leave_the_cursor_on_a_boundary() {
    let (mut ed, mut clip) = editor("");
    typed(&mut ed, &mut clip, "\na");
    ed.key(Key::Ctrl('c'), &mut clip);
    typed(&mut ed, &mut clip, "\u{301}");
    ed.key(Key::Backspace, &mut clip);
    typed(&mut ed, &mut clip, "é");
    ed.key(Key::Ctrl('z'), &mut clip);
    assert_eq!((ed.text(), ed.cursor()), ("\na", 2));
    ed.key(Key::Ctrl('y'), &mut clip);
    assert_eq!((ed.text(), ed.cursor()), ("\né", 3));
}

#[test]
fn save_view_and_close_guard_unsaved_changes() {
    let (mut ed, mut clip) = editor("x");
    assert_eq!(ed.key(Key::Ctrl('e'), &mut clip), EditorAction::View);
    assert_eq!(ed.key(Key::Ctrl('q'), &mut clip), EditorAction::Close);
    // Unsaved: Ctrl+Q saves first; if that fails, Ctrl+Q right after
    // closes.
    typed(&mut ed, &mut clip, "y");
    assert_eq!(
        ed.key(Key::Ctrl('q'), &mut clip),
        EditorAction::SaveAndClose
    );
    // Any other key disarms it.
    ed.key(Key::Left, &mut clip);
    assert_eq!(
        ed.key(Key::Ctrl('q'), &mut clip),
        EditorAction::SaveAndClose
    );
    assert_eq!(ed.key(Key::Ctrl('q'), &mut clip), EditorAction::Close);
    assert_eq!(ed.key(Key::Ctrl('s'), &mut clip), EditorAction::Save);
    ed.saved();
    assert_eq!(ed.key(Key::Ctrl('q'), &mut clip), EditorAction::Close);
}

#[test]
fn refusals_and_too_large_pastes_say_so() {
    let (mut ed, mut clip) = editor("");
    let paste = |text: &str, cut| Key::Paste {
        text: Zeroizing::new(text.into()),
        cut,
        cleaned: false,
    };
    // A paste the decoder had to cut is refused whole.
    ed.key(paste("start of a huge paste", true), &mut clip);
    assert_eq!(ed.text(), "");
    assert_eq!(ed.notice(), Some(PASTE_TOO_LARGE));
    assert!(!ed.is_dirty());
    ed.key(paste("a\n\tb", false), &mut clip);
    assert_eq!(ed.text(), "a\n\tb");
    // Found by review: an empty paste deleted the selection.
    ed.key(Key::Ctrl('a'), &mut clip);
    let empty = Key::Paste {
        text: Zeroizing::new(String::new()),
        cut: false,
        cleaned: false,
    };
    ed.key(empty, &mut clip);
    assert_eq!(ed.text(), "a\n\tb");

    let full = "a".repeat(crate::storage::vault::codec::MAX_BODY_BYTES);
    let (mut ed, mut clip) = editor(&full);
    typed(&mut ed, &mut clip, "b");
    assert_eq!(ed.text().len(), full.len());
    assert_eq!(ed.notice(), Some(FULL));
    assert!(!ed.is_dirty());
}

/// A cleaned paste goes in and says so until the next key; a clean
/// one says nothing; a cleaned paste into a full note says only that
/// the note is full; Ctrl+Z takes the paste back whole.
#[test]
fn cleaned_pastes_say_so() {
    let paste = |text: &str, cleaned| Key::Paste {
        text: Zeroizing::new(text.into()),
        cut: false,
        cleaned,
    };
    let (mut ed, mut clip) = editor("x");
    ed.key(paste("plain", false), &mut clip);
    assert_eq!(ed.notice(), None);
    ed.key(paste("ab", true), &mut clip);
    assert_eq!(ed.text(), "plainabx");
    assert_eq!(ed.notice(), Some(PASTE_CLEANED));
    ed.key(Key::Ctrl('z'), &mut clip);
    assert_eq!(ed.text(), "plainx");
    assert_eq!(ed.notice(), None);

    let full = "a".repeat(crate::storage::vault::codec::MAX_BODY_BYTES);
    let (mut ed, mut clip) = editor(&full);
    ed.key(paste("b", true), &mut clip);
    assert_eq!(ed.notice(), Some(FULL));
}

fn any_key() -> impl Strategy<Value = Key> {
    prop_oneof![
        prop::sample::select(
            &[
                'a', 'p', 'é', ' ', '😀', '\u{301}', '(', ')', '[', ']', '#', '^'
            ][..]
        )
        .prop_map(Key::Char),
        prop::sample::select(&['a', 'c', 'x', 'v', 'z', 'y', 'q', 's', 'e'][..])
            .prop_map(Key::Ctrl),
        prop::sample::select(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17][..])
            .prop_map(|i| match i {
                0 => Key::Left,
                1 => Key::Right,
                2 => Key::Up,
                3 => Key::Down,
                4 => Key::Home,
                5 => Key::End,
                6 => Key::PageUp,
                7 => Key::PageDown,
                8 => Key::ShiftLeft,
                9 => Key::ShiftRight,
                10 => Key::ShiftUp,
                11 => Key::ShiftDown,
                12 => Key::ShiftHome,
                13 => Key::Enter,
                14 => Key::Backspace,
                15 => Key::Tab,
                16 => Key::Esc,
                _ => Key::Delete,
            }),
    ]
}

/// A key, or a mouse event on a text position (picked among the
/// text's graphemes) and maybe on a row of the list.
#[derive(Debug)]
enum Input {
    Key(Key),
    Mouse(MouseEvent, usize, Option<usize>),
}

fn any_input() -> impl Strategy<Value = Input> {
    let event = prop::sample::select(
        &[
            MouseEvent::Press,
            MouseEvent::Drag,
            MouseEvent::Release,
            MouseEvent::WheelUp,
            MouseEvent::WheelDown,
            MouseEvent::Move,
        ][..],
    );
    prop_oneof![
        4 => any_key().prop_map(Input::Key),
        1 => (event, any::<usize>(), prop::option::of(0..10usize))
            .prop_map(|(event, at, row)| Input::Mouse(event, at, row)),
    ]
}

proptest! {
    /// Any keys and mouse events on any text, through `key_in` and
    /// `mouse_in` with link suggestions (on every kind of list):
    /// no panic, the cursor and selection ends stay inside the text on
    /// grapheme boundaries, and an open list is valid (brackets
    /// included: they pair, step over, delete in pairs and wrap).
    #[test]
    fn any_keys_keep_cursor_and_selection_valid(
        text in "[ab \r\n.é😀\u{301}()\\[\\]]{0,30}",
        inputs in prop::collection::vec(any_input(), 0..60),
        prefix in prop::sample::select(vec!["", "[[", "[[#", "[[#^", "[[pa#", "[[pa#^"]),
    ) {
        // A heading and blocks of its own, for `[[#` and `[[#^`.
        let text = format!("{text}\n\n# Own head\n\nown para ^o1\n\nown plain\n");
        let (mut ed, mut clip) = editor(&text);
        // More notes than the list shows, some starting with `p`.
        let names = ["pa", "pb", "a/pc", "b/pa", "pe", "pf", "pg", "ph", "pi", "x"];
        let notes = crate::notes::index::tests::notes(
            names
                .iter()
                .zip(1u8..)
                .map(|(name, id)| {
                    let (folder, title) = name.rsplit_once('/').unwrap_or(("", name));
                    // Headings to list after `[[pa#`, one that cannot
                    // be linked (`]`).
                    crate::notes::index::tests::note(
                        id,
                        folder,
                        title,
                        "# pa\n## a p\n# x]y\n\npara ^p1\n\nplain a\n",
                    )
                })
                .collect(),
        );
        // Often into a heading or block list first: random keys alone
        // seldom type `[[#^`.
        let inputs = prefix.chars().map(|c| Input::Key(Key::Char(c))).chain(inputs);
        for input in inputs {
            // Up, Down and Esc, and the wheel over an open list,
            // never change the text.
            let open = ed.suggestions().map_or(0, |list| list.entries.len());
            let moves_list = open > 0
                && match &input {
                    Input::Key(key) => matches!(key, Key::Up | Key::Down | Key::Esc),
                    Input::Mouse(event, _, row) => {
                        row.is_some_and(|row| row < open)
                            && matches!(event, MouseEvent::WheelUp | MouseEvent::WheelDown)
                    }
                };
            let before = ed.text().to_owned();
            match input {
                Input::Key(key) => {
                    ed.key_in(key, &mut clip, &notes);
                }
                Input::Mouse(event, at, row) => {
                    let starts: Vec<usize> = ed
                        .text()
                        .grapheme_indices(true)
                        .map(|(i, _)| i)
                        .chain([ed.text().len()])
                        .collect();
                    let at = starts[at % starts.len()];
                    ed.mouse_in(event, Some(at), row, Instant::now(), &notes);
                }
            }
            if moves_list {
                prop_assert_eq!(ed.text(), before.as_str());
            }
            if let Some(list) = ed.suggestions() {
                prop_assert!(!list.entries.is_empty());
                prop_assert!(list.highlight < list.entries.len());
                prop_assert!(list.top <= list.highlight);
                prop_assert!(list.highlight < list.top + suggest::ROWS);
                // The edited text's blocks, kept and moved while typing
                // in the link, are those a fresh parse finds.
                if matches!(list.source, suggest::Source::Blocks(None)) {
                    let kept: Vec<_> =
                        ed.blocks.iter().map(|b| (b.text.clone(), b.id.clone())).collect();
                    let fresh: Vec<_> = crate::md::blocks::blocks(ed.text())
                        .into_iter()
                        .map(|b| (b.text, b.id))
                        .collect();
                    prop_assert_eq!(kept, fresh);
                }
                // Every entry has its text: a note, heading or block.
                prop_assert!((0..list.entries.len()).all(|i| ed.suggestion_label(i, &notes).is_some()));
                prop_assert!(suggest::target(ed.text(), ed.cursor()).is_some());
            }
            let len = ed.text().len();
            prop_assert!(ed.cursor() <= len && ed.text().is_char_boundary(ed.cursor()));
            let on_grapheme = |at: usize| {
                at == len || ed.text().grapheme_indices(true).any(|(i, _)| i == at)
            };
            prop_assert!(on_grapheme(ed.cursor()), "cursor inside a grapheme");
            if let Some(range) = ed.selection() {
                prop_assert!(range.end <= len);
                prop_assert!(on_grapheme(range.start), "selection starts inside a grapheme");
                prop_assert!(on_grapheme(range.end), "selection ends inside a grapheme");
            }
        }
    }
}

/// What the block menu's test does: a key, a right click at an
/// offset (snapped to a grapheme), or a mouse event on a menu entry
/// or off the menu.
#[derive(Debug)]
enum MenuInput {
    Key(Key),
    Open(usize),
    Mouse(MouseEvent, Option<menu::Hit>),
}

fn any_menu_input() -> impl Strategy<Value = MenuInput> {
    let event = prop::sample::select(
        &[
            MouseEvent::Press,
            MouseEvent::Drag,
            MouseEvent::Release,
            MouseEvent::WheelUp,
            MouseEvent::WheelDown,
            MouseEvent::Move,
            MouseEvent::RightPress,
        ][..],
    );
    // Past the entries too: the menu must refuse those.
    let hit = prop::option::of(prop_oneof![
        (0..10usize).prop_map(menu::Hit::Main),
        (0..16usize).prop_map(menu::Hit::Sub),
        (0..8usize, 0..8usize).prop_map(|(c, r)| menu::Hit::Grid(c, r)),
    ]);
    prop_oneof![
        3 => any_key().prop_map(MenuInput::Key),
        1 => any::<usize>().prop_map(MenuInput::Open),
        3 => (event, hit).prop_map(|(event, hit)| MenuInput::Mouse(event, hit)),
    ]
}

proptest! {
    /// The block menu (decision 0085) under any keys, right clicks
    /// and mouse events on any live note: no panic; the menu and the
    /// link list are never open together; the menu's indexes stay in
    /// its entries; whatever the menu itself takes only inserts text
    /// (every byte before it kept, in order, around one insertion);
    /// the cursor stays on a grapheme boundary.
    #[test]
    fn the_block_menu_only_inserts(
        text in "[ab \r\n|#>`$é\u{301}-]{0,40}",
        inputs in prop::collection::vec(any_menu_input(), 0..60),
    ) {
        let (mut ed, mut clip) = editor(&text);
        ed.set_live(true);
        let notes = crate::notes::index::tests::notes(Vec::new());
        for input in inputs {
            let before = ed.text().to_owned();
            let taken = match input {
                // As `key_in` does: the menu first.
                MenuInput::Key(key) => {
                    if ed.menu_key(&key).is_some() {
                        true
                    } else {
                        ed.key_in(key, &mut clip, &notes);
                        false
                    }
                }
                MenuInput::Open(at) => {
                    let starts: Vec<usize> = ed
                        .text()
                        .grapheme_indices(true)
                        .map(|(i, _)| i)
                        .chain([ed.text().len()])
                        .collect();
                    ed.open_menu(starts[at % starts.len()], (0, 0));
                    false
                }
                MenuInput::Mouse(event, hit) => ed.menu_mouse(event, hit),
            };
            let after = ed.text();
            if taken {
                let kept_start = before
                    .bytes()
                    .zip(after.bytes())
                    .take_while(|(a, b)| a == b)
                    .count();
                let kept_end = before
                    .bytes()
                    .rev()
                    .zip(after.bytes().rev())
                    .take_while(|(a, b)| a == b)
                    .count()
                    .min(before.len() - kept_start);
                prop_assert_eq!(kept_start + kept_end, before.len(), "{:?} to {:?}", before, after);
            }
            prop_assert!(ed.menu().is_none() || ed.suggestions().is_none());
            if let Some(open) = ed.menu() {
                prop_assert!(open.main < menu::MAIN.len());
                if let Some(i) = open.sub {
                    prop_assert!(open.submenu().is_some_and(|entries| i < entries.len()));
                }
            }
            let len = after.len();
            prop_assert!(ed.cursor() <= len && after.is_char_boundary(ed.cursor()));
            let on_grapheme = |at: usize| {
                at == len || after.grapheme_indices(true).any(|(i, _)| i == at)
            };
            prop_assert!(on_grapheme(ed.cursor()), "cursor inside a grapheme");
        }
    }
}

/// Each table's rows and each row's cells, as the view boxes them.
fn table_shapes(text: &str) -> Vec<Vec<usize>> {
    live::parse(text, true)
        .layout
        .tables
        .iter()
        .map(|t| t.rows.iter().map(|(_, cells)| cells.len()).collect())
        .collect()
}

/// The keys that broke live tables (decision 0086, step TF6), at the
/// start, inside and at the end of every cell: none changes the
/// table's rows or cells now. A `|` goes in as `\|`, Enter moves to
/// the cell below (a new row from the last), Backspace and Delete at a
/// cell's edge do nothing, a paste of lines and an edit over cells are
/// refused with a notice, and whole rows may still be deleted.
#[test]
fn keys_never_break_a_live_table() {
    let table = "before\n\n| ab | cd |\n| --- | --- |\n| ef | gh |\n\nafter";
    let want = table_shapes(table);
    let paste = |t: &str| Key::Paste {
        text: Zeroizing::new(t.to_owned()),
        cut: false,
        cleaned: false,
    };
    let ops = || -> Vec<Vec<Key>> {
        vec![
            vec![Key::Enter],
            vec![Key::Backspace, Key::Backspace, Key::Backspace],
            vec![Key::Delete, Key::Delete, Key::Delete],
            vec![Key::Char('|')],
            vec![Key::Char('\\'), Key::Char('|')],
            vec![paste("a\nb")],
            vec![paste("x|y")],
            vec![Key::ShiftEnd, Key::Delete],
            vec![Key::ShiftDown, Key::Delete],
            vec![
                Key::ShiftRight,
                Key::ShiftRight,
                Key::ShiftRight,
                Key::ShiftRight,
                Key::Char('z'),
            ],
            vec![Key::ShiftUp, Key::Ctrl('x')],
        ]
    };
    let cells: Vec<usize> = ["ab |", "cd |", "ef |", "gh |"]
        .iter()
        .map(|c| table.find(c).unwrap())
        .collect();
    for n in 0..ops().len() {
        for &cell in &cells {
            for at in [cell, cell + 1, cell + 2] {
                let (mut ed, mut clip) = editor(table);
                ed.set_live(true);
                ed.jump_to(at);
                for key in ops().swap_remove(n) {
                    ed.key(key, &mut clip);
                }
                let got = table_shapes(ed.text());
                // Enter from the last row adds a full row.
                let grown = got.len() == 1
                    && got[0].len() == want[0].len() + 1
                    && got[0][..want[0].len()] == want[0][..];
                assert!(got == want || grown, "op {n} at {at}: {:?}", ed.text());
            }
        }
    }
    let (mut ed, mut clip) = editor(table);
    ed.set_live(true);
    let ab = table.find("ab").unwrap();
    // `|` escaped; Enter to the cell below, at its text's end.
    ed.jump_to(ab + 1);
    ed.key(Key::Char('|'), &mut clip);
    assert!(ed.text().contains("| a\\|b | cd |"));
    ed.key(Key::Enter, &mut clip);
    assert_eq!(ed.cursor(), ed.text().find("ef |").unwrap() + 2);
    // A paste of lines: refused, said.
    ed.key(paste("1\n2"), &mut clip);
    assert_eq!(ed.notice(), Some(cells::guard::ONE_LINE));
    // A selection over two cells: refused, said; the selection stays.
    ed.jump_to(ed.text().find("ef |").unwrap());
    keys(&mut ed, &mut clip, (0..5).map(|_| Key::ShiftRight));
    let selected_before = ed.selection();
    ed.key(Key::Delete, &mut clip);
    assert_eq!(ed.notice(), Some(cells::guard::CROSSES));
    assert_eq!(ed.selection(), selected_before);
    // A cut over two cells: refused, and nothing copied.
    clip.set("kept");
    ed.key(Key::Ctrl('x'), &mut clip);
    assert_eq!(
        (ed.notice(), clip.get()),
        (Some(cells::guard::CROSSES), Some("kept"))
    );
    // Backspace at a cell's start: nothing, no notice.
    let text = ed.text().to_owned();
    ed.jump_to(text.find("cd").unwrap());
    ed.key(Key::Backspace, &mut clip);
    assert_eq!((ed.text(), ed.notice()), (text.as_str(), None));
    // A whole row with its line break, selected: deleted.
    let row = text.find("| ef").unwrap();
    ed.select(row..text.find("\n\nafter").unwrap() + 1);
    ed.key(Key::Delete, &mut clip);
    assert_eq!(table_shapes(ed.text()), [vec![2]]);
    // In a link being typed, `|` is refused: it would split the cell.
    let (mut ed, mut clip) = editor(table);
    ed.set_live(true);
    ed.jump_to(table.find("cd").unwrap() + 2);
    typed(&mut ed, &mut clip, "[[pl");
    ed.key(Key::Char('|'), &mut clip);
    assert_eq!(ed.notice(), Some(TABLE_ALIAS));
    assert!(ed.text().contains("| cd[[pl]] |"));
}

/// Keys for `live_tables_survive_any_keys`: moves, selections, cut,
/// copy and paste, Tab, Enter, undo, risky characters and pastes.
fn any_table_key() -> impl Strategy<Value = Key> {
    let fixed = |i: usize| match i {
        0 => Key::Enter,
        1 => Key::Tab,
        2 => Key::BackTab,
        3 => Key::Backspace,
        4 => Key::Delete,
        5 => Key::Left,
        6 => Key::Right,
        7 => Key::Up,
        8 => Key::Down,
        9 => Key::Home,
        10 => Key::End,
        11 => Key::ShiftLeft,
        12 => Key::ShiftRight,
        13 => Key::ShiftUp,
        14 => Key::ShiftDown,
        15 => Key::ShiftHome,
        16 => Key::ShiftEnd,
        17 => Key::Ctrl('c'),
        18 => Key::Ctrl('x'),
        19 => Key::Ctrl('v'),
        20 => Key::Ctrl('z'),
        _ => Key::Ctrl('y'),
    };
    const CHARS: [char; 10] = ['a', ' ', '|', '\\', '-', '#', '>', '`', '[', ']'];
    prop_oneof![
        4 => (0..22usize).prop_map(fixed),
        3 => (0..CHARS.len()).prop_map(|i| Key::Char(CHARS[i])),
        1 => "[a|\\\\\n -]{1,4}".prop_map(|t| Key::Paste {
            text: Zeroizing::new(t),
            cut: false,
            cleaned: false,
        }),
    ]
}

proptest! {
    /// Any keys in a live table (selections, cut, paste, Tab, Enter,
    /// undo included), while the cursor is in it: unless a selection
    /// held the whole table, it stays one table, every row as wide as
    /// the header, as the view counts cells.
    #[test]
    fn live_tables_survive_any_keys(
        table in prop::sample::select(vec![
            "| ab | cd |\n| --- | --- |\n| ef | gh |",
            "| a | b | c |\n| :-- | :-: | --: |\n| d | e | f |\n| g | h | i |",
            "> | ab | cd |\n> | --- | --- |\n> | ef | gh |",
        ]),
        start in 0..8usize,
        inputs in prop::collection::vec(any_table_key(), 0..40),
    ) {
        let text = format!("before\n\n{table}\n\nafter");
        let columns = table_shapes(&text)[0][0];
        let (mut ed, mut clip) = editor(&text);
        ed.set_live(true);
        // Into one of its cells first.
        let cells: Vec<usize> = text.match_indices(|c: char| c.is_ascii_lowercase()).map(|(i, _)| i).filter(|&i| text[..i].contains('|')).collect();
        ed.jump_to(cells[start % cells.len()]);
        for key in inputs {
            // Out of the table: lines typed under it join it, as
            // Markdown reads them; not the guards' to stop.
            if cells::Cells::around(ed.text(), ed.cursor()).is_none() {
                return Ok(());
            }
            // A selection holding the whole table: it may go.
            let span = {
                let t = ed.text();
                let first = t.find('|').unwrap_or(0);
                let first = t[..first].rfind('\n').map_or(0, |i| i + 1);
                let last = t.rfind('|').unwrap_or(t.len());
                first..last
            };
            if ed.selection().is_some_and(|s| s.start <= span.start && s.end > span.end) {
                return Ok(());
            }
            ed.key(key, &mut clip);
            let shapes = table_shapes(ed.text());
            prop_assert_eq!(shapes.len(), 1, "{:?}", ed.text());
            prop_assert!(
                shapes[0].iter().all(|&cells| cells == columns),
                "{:?}: {:?}", shapes, ed.text()
            );
        }
    }
}

/// Live mode parses the text once per change (steps PT1 to PT9): keys
/// that only move the cursor, through a table's cells and out of it,
/// and the screen drawn after them, all use the kept parse; an edit or
/// an undo makes one new parse, kept in turn. Before, each key in a
/// table parsed the whole note about four times (512 KiB: 335 ms a key).
#[test]
fn moves_reuse_the_kept_parse_and_edits_make_one() {
    use crate::notes::settings::Settings;
    use crate::screens::editor::view::View;
    use crate::ui::grid::Grid;
    // Already padded, so leaving it changes nothing.
    let text = "before\n\n| a   | bbbb |\n| --- | ---- |\n| cc  | d    |\n\nafter";
    let (mut ed, mut clip) = editor(text);
    ed.set_live(true);
    let mut view = View::live();
    let mut draw = |ed: &mut Editor| {
        let mut grid = Grid::new(40, 12);
        view.draw(&mut grid, ed, "n", Settings { readable: None });
    };
    draw(&mut ed);
    let kept = ed.parsed(true);
    for key in [
        Key::Down,
        Key::Down,
        Key::Right,
        Key::Tab,
        Key::Down,
        Key::Down,
    ] {
        ed.key(key, &mut clip);
        draw(&mut ed);
    }
    assert_eq!(ed.text(), text, "only moves");
    assert!(Rc::ptr_eq(&kept, &ed.parsed(true)), "moves parse nothing");
    // Into a cell and typing: one new parse, kept for the draw after.
    keys(&mut ed, &mut clip, [Key::Up, Key::Up, Key::Char('x')]);
    assert_ne!(ed.text(), text);
    let typed = ed.parsed(true);
    assert!(!Rc::ptr_eq(&kept, &typed), "an edit parses again");
    draw(&mut ed);
    assert!(Rc::ptr_eq(&typed, &ed.parsed(true)), "the draw uses it");
    ed.key(Key::Ctrl('z'), &mut clip);
    assert_eq!(ed.text(), text);
    assert!(!Rc::ptr_eq(&typed, &ed.parsed(true)), "undo parses again");
    // The table code takes either indent; the readable column's draw
    // wants its own, made once.
    let any = ed.parsed_any();
    assert!(Rc::ptr_eq(&any, &ed.parsed(true)));
    let unindented = ed.parsed(false);
    assert!(Rc::ptr_eq(&unindented, &ed.parsed_any()));
    assert!(Rc::ptr_eq(&unindented, &ed.parsed(false)));
}
