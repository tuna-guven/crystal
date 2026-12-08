//! Tests of `editor::suggest::ids` (`super`), in a file of their own so
//! the code file stays short (step AR10).

use std::time::Instant;

use proptest::prelude::*;

use super::super::tests::{at_end, chars, rows_of, send, with_blocks};
use super::*;
use crate::md::blocks::blocks;
use crate::notes::index::tests::{note, notes};
use crate::screens::editor::EditorAction;
use crate::screens::shell::keys::{Key, MouseEvent};
use crate::ui::clipboard::Clipboard;

#[test]
fn a_block_without_id_in_another_note_is_asked_of_the_session() {
    let n = with_blocks();
    let (mut ed, mut clip) = with_ids("");
    send(&mut ed, &mut clip, &n, chars("[[plan#^no"));
    assert_eq!(rows_of(&ed, &n), ["No id here"]);
    // Enter asks; nothing is written before the session saved.
    assert_eq!(
        ed.key_in(Key::Enter, &mut clip, &n),
        EditorAction::LinkBlock
    );
    assert_eq!(ed.text(), "[[plan#^no]]");
    assert!(ed.suggestions().is_none());
    assert_eq!(ed.notice(), None);
    let request = ed.take_block_request().unwrap();
    assert!(ed.take_block_request().is_none(), "taken once");
    let body = n.note(0).body.as_str();
    assert_eq!(
        (request.note, &body[request.block.clone()]),
        (0, "No id here")
    );
    assert_eq!(request.id(), "abcdef");
    // Saved there: the link, one undo step, the cursor after `]]`.
    assert!(ed.link_block(&request));
    assert_eq!(ed.text(), "[[plan#^abcdef]]");
    assert_eq!(ed.cursor, ed.text().len());
    assert!(ed.is_dirty());
    ed.key_in(Key::Ctrl('z'), &mut clip, &n);
    assert_eq!(ed.text(), "[[plan#^no]]");
    // Not written when the cursor left the link, or the link changed.
    send(&mut ed, &mut clip, &n, [Key::Left]);
    assert!(!ed.link_block(&request));
    send(
        &mut ed,
        &mut clip,
        &n,
        [Key::End, Key::Left, Key::Left, Key::Backspace],
    );
    assert!(!ed.link_block(&request));
    assert_eq!(ed.text(), "[[plan#^n]]");
    // Any later key drops a request not taken; a click asks too.
    let (mut ed, mut clip) = with_ids("");
    send(&mut ed, &mut clip, &n, chars("[[plan#^no"));
    send(&mut ed, &mut clip, &n, [Key::Enter, Key::Left]);
    assert!(ed.take_block_request().is_none());
    let (mut ed, mut clip) = with_ids("");
    send(&mut ed, &mut clip, &n, chars("[[plan#^no"));
    let action = ed.mouse_in(MouseEvent::Press, None, Some(0), Instant::now(), &n);
    assert_eq!(action, EditorAction::LinkBlock);
    assert!(ed.take_block_request().is_some());
    // An id taken in that note is drawn again; none, a notice.
    let taken = notes(vec![note(1, "", "plan", "x ^abcdef\n\nNo id here\n")]);
    let (mut ed, mut clip) = with_ids("");
    ed.random = counting;
    NEXT.set(0);
    send(
        &mut ed,
        &mut clip,
        &taken,
        chars("[[plan#^no").into_iter().chain([Key::Enter]),
    );
    assert_ne!(ed.take_block_request().unwrap().id(), "abcdef");
    let (mut ed, mut clip) = with_ids("");
    ed.random = failing;
    send(
        &mut ed,
        &mut clip,
        &n,
        chars("[[plan#^no").into_iter().chain([Key::Enter]),
    );
    assert!(ed.take_block_request().is_none());
    assert_eq!(ed.notice(), Some(NO_NEW_ID));
    // That note full: a notice, no request.
    let full = format!("No id here\n{}", "x".repeat(MAX_BODY_BYTES - 11 - 7));
    let full = notes(vec![note(1, "", "plan", &full)]);
    let (mut ed, mut clip) = with_ids("");
    send(
        &mut ed,
        &mut clip,
        &full,
        chars("[[plan#^no").into_iter().chain([Key::Enter]),
    );
    assert!(ed.take_block_request().is_none());
    assert_eq!(ed.notice(), Some(ID_FULL));
    // No blocks in a text note, or for a missing note.
    for typed in ["[[todo.txt#^", "[[nope#^"] {
        let (mut ed, mut clip) = at_end("");
        send(&mut ed, &mut clip, &n, chars(typed));
        assert!(ed.suggestions().is_none(), "{typed}");
    }
}

/// Random sources for new ids: bytes 0, 1, 2, … (`abcdef`).
fn fixed(buf: &mut [u8]) -> Result<(), Errno> {
    for (i, b) in buf.iter_mut().enumerate() {
        *b = u8::try_from(i).unwrap();
    }
    Ok(())
}

thread_local! {
    static NEXT: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

/// Counts on across calls in this thread: a new id each time.
fn counting(buf: &mut [u8]) -> Result<(), Errno> {
    for b in buf {
        *b = NEXT.get();
        NEXT.set(NEXT.get().wrapping_add(1));
    }
    Ok(())
}

/// Only bytes that rejection sampling drops.
fn high(buf: &mut [u8]) -> Result<(), Errno> {
    buf.fill(255);
    Ok(())
}

fn failing(_: &mut [u8]) -> Result<(), Errno> {
    Err(Errno::NOSYS)
}

#[test]
fn new_ids_are_six_unbiased_characters_not_taken() {
    let text = |id: Option<[u8; ID_LEN]>| id.map(|id| String::from_utf8(id.to_vec()).unwrap());
    assert_eq!(text(new_id(fixed, |_| false)), Some("abcdef".into()));
    // 252 and up are dropped; 36 is `a` again, 71 and 251 are `9`.
    fn skips(buf: &mut [u8]) -> Result<(), Errno> {
        buf[..8].copy_from_slice(&[252, 255, 36, 37, 71, 251, 0, 9]);
        Ok(())
    }
    assert_eq!(text(new_id(skips, |_| false)), Some("ab99aj".into()));
    // Taken ids are drawn again, at most 8 times.
    NEXT.set(0);
    assert_eq!(
        text(new_id(counting, |id| id == "abcdef")),
        Some("qrstuv".into())
    );
    assert_eq!(new_id(fixed, |_| true), None);
    // A failing source, or one that never gives a usable byte.
    assert_eq!(new_id(failing, |_| false), None);
    assert_eq!(new_id(high, |_| false), None);
}

/// An editor on `text`, the cursor at its end, ids from `fixed`.
fn with_ids(text: &str) -> (Editor, Clipboard) {
    let (mut ed, clip) = at_end(text);
    ed.random = fixed;
    (ed, clip)
}

#[test]
fn a_new_id_goes_into_the_edited_text_with_the_link() {
    let n = with_blocks();
    // A block before the link.
    let (mut ed, mut clip) = with_ids("Para one\n\nPara two ^p\n\nsee ");
    send(&mut ed, &mut clip, &n, chars("[[#^one"));
    // The paragraph typed in holds `one` too.
    assert_eq!(rows_of(&ed, &n), ["Para one", "see [[#^one]]"]);
    send(&mut ed, &mut clip, &n, [Key::Enter]);
    assert_eq!(
        ed.text(),
        "Para one ^abcdef\n\nPara two ^p\n\nsee [[#^abcdef]]"
    );
    assert_eq!(ed.cursor(), ed.text().len());
    assert!(
        notes(vec![note(1, "", "t", ed.text())])
            .resolve(0, "#^abcdef")
            .is_ok()
    );
    // One undo step, and redo.
    ed.key_in(Key::Ctrl('z'), &mut clip, &n);
    assert_eq!(ed.text(), "Para one\n\nPara two ^p\n\nsee [[#^one]]");
    ed.key_in(Key::Ctrl('y'), &mut clip, &n);
    assert!(ed.text().starts_with("Para one ^abcdef"));
    // A block after the link.
    let mut ed = Editor::new("\n\nLater para\n").unwrap();
    ed.random = fixed;
    send(&mut ed, &mut clip, &n, chars("see [[#^lat"));
    send(&mut ed, &mut clip, &n, [Key::Enter]);
    assert_eq!(ed.text(), "see [[#^abcdef]]\n\nLater para ^abcdef\n");
    assert_eq!(ed.cursor(), "see [[#^abcdef]]".len());
    // The paragraph the link is typed in.
    let (mut ed, mut clip) = with_ids("see ");
    send(&mut ed, &mut clip, &n, chars("[[#^see"));
    send(&mut ed, &mut clip, &n, [Key::Enter]);
    assert_eq!(ed.text(), "see [[#^abcdef]] ^abcdef");
    assert_eq!(ed.cursor(), "see [[#^abcdef]]".len());
}

#[test]
fn no_new_id_when_refused_taken_or_full() {
    let n = with_blocks();
    // `1.` would start a list: `add_id` refuses.
    let (mut ed, mut clip) = with_ids("a\n1.\n\nsee ");
    send(&mut ed, &mut clip, &n, chars("[[#^1"));
    assert_eq!(rows_of(&ed, &n), ["a", "see [[#^1]]"]);
    send(&mut ed, &mut clip, &n, [Key::Enter]);
    assert_eq!(ed.text(), "a\n1.\n\nsee [[#^1]]");
    assert_eq!(ed.notice(), Some(ID_REFUSED));
    // Every id drawn is taken (any line's, even in code).
    let (mut ed, mut clip) = with_ids("Para\n\n```\nx ^abcdef\n```\n\n");
    send(&mut ed, &mut clip, &n, chars("[[#^para"));
    send(&mut ed, &mut clip, &n, [Key::Enter]);
    assert_eq!(ed.notice(), Some(NO_NEW_ID));
    assert!(ed.text().starts_with("Para\n"));
    // No randomness.
    let (mut ed, mut clip) = at_end("Para\n\n");
    ed.random = failing;
    send(&mut ed, &mut clip, &n, chars("[[#^"));
    send(&mut ed, &mut clip, &n, [Key::Enter]);
    assert_eq!(ed.notice(), Some(NO_NEW_ID));
    assert_eq!(ed.text(), "Para\n\n[[#^]]");
    // No room: 8 bytes left (`[[#^]]` took 6), 14 needed.
    let big = format!("{}\n\n", "b".repeat(MAX_BODY_BYTES - 16));
    let (mut ed, mut clip) = with_ids(&big);
    send(&mut ed, &mut clip, &n, chars("[[#^"));
    assert_eq!(MAX_BODY_BYTES - ed.text().len(), 8);
    send(&mut ed, &mut clip, &n, [Key::Enter]);
    assert_eq!(ed.notice(), Some(ID_FULL));
    assert!(ed.text().ends_with("\n\n[[#^]]"));
}

proptest! {
    /// Any blocks: a block chosen with Enter writes a link that
    /// resolves to that note when it has an id, and changes nothing
    /// (a notice) when it has none; in another note and in the edited
    /// one.
    #[test]
    fn block_links_resolve(
        paragraphs in prop::collection::vec("(- )?[a-cé `*]{1,8}( \\^[a-z0-9]{1,4})?", 1..6),
        pick in any::<prop::sample::Index>(),
        own in any::<bool>(),
    ) {
        let body = paragraphs.join("\n\n");
        let own_start = format!("{body}\n\n");
        let (start, typed) = if own { (own_start.as_str(), "[[#^") } else { ("", "[[t#^") };
        let n = notes(vec![note(1, "", "t", &body)]);
        let (mut ed, mut clip) = at_end(start);
        ed.set_note(own.then_some(0), true);
        NEXT.set(0);
        ed.random = counting;
        send(&mut ed, &mut clip, &n, chars(typed));
        let Some(list) = ed.suggestions() else {
            return Ok(());
        };
        let downs = pick.index(list.entries.len());
        let has_id = !ed.suggestion_label(downs, &n).unwrap().2.is_empty();
        let before = ed.text().to_owned();
        send(&mut ed, &mut clip, &n, (0..downs).map(|_| Key::Down));
        send(&mut ed, &mut clip, &n, [Key::Enter]);
        let text = ed.text().to_owned();
        if !has_id && !own {
            // Another note: asked of the session, nothing written
            // yet; once it saved the id there, the link resolves.
            prop_assert_eq!(&text, &before);
            let Some(request) = ed.take_block_request() else {
                prop_assert_eq!(ed.notice(), Some(ID_REFUSED));
                return Ok(());
            };
            let block = blocks(&body).into_iter().find(|b| b.text == request.block).unwrap();
            let Some(saved) = add_id(&body, &block, request.id()) else {
                // The session refuses it too: no link.
                return Ok(());
            };
            prop_assert!(ed.link_block(&request));
            let text = ed.text();
            let link = &text[text.rfind("[[").unwrap() + 2..text.len() - 2];
            let n = notes(vec![note(1, "", "t", &saved)]);
            let resolved = n.resolve(0, link).map(|(to, f)| (to, f.is_some()));
            prop_assert_eq!(resolved, Ok((0, true)), "{:?}", link);
            return Ok(());
        }
        if !has_id && ed.notice() == Some(ID_REFUSED) {
            prop_assert_eq!(&text, &before);
            return Ok(());
        }
        if !has_id {
            // A new id: ` ^` and 6 of `a-z0-9` at the block's end, the
            // same 6 in the link (the `]]` was typed already); one
            // undo step takes both back.
            prop_assert_eq!(text.len(), before.len() + 14);
            let link_id = &text[text.rfind("[[#^").unwrap() + 4..text.rfind("]]").unwrap()];
            prop_assert_eq!(link_id.len(), ID_LEN);
            prop_assert!(link_id.bytes().all(|b| ID_ALPHABET.contains(&b)));
            let suffix = format!(" ^{link_id}");
            prop_assert_eq!(text.matches(&suffix).count(), 1);
            ed.key_in(Key::Ctrl('z'), &mut clip, &n);
            prop_assert_eq!(ed.text(), before.as_str());
        }
        // The link up to its own `]]`: a new id can follow it.
        let start = text.rfind("[[").unwrap() + 2;
        let link = &text[start..start + text[start..].find("]]").unwrap()];
        let resolved = if own {
            notes(vec![note(1, "", "t", &text)]).resolve(0, link).map(|(to, f)| (to, f.is_some()))
        } else {
            n.resolve(0, link).map(|(to, f)| (to, f.is_some()))
        };
        prop_assert_eq!(resolved, Ok((0, true)), "{:?}", link);
    }
}
