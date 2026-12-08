//! What the loop does for the editor: open a note (creating a missing
//! one after a question), save (from the editor, from the shell, before a
//! lock), follow a link into another note, save a new `^id` into the note
//! it names (decision 0075), and keep the screen where it was.

// Decision 0093: an age error passes through here on its way to the
// user, and none may be dropped unseen (`let _ =`, `.ok();`).
#![cfg_attr(
    not(test),
    deny(clippy::let_underscore_must_use, clippy::unused_result_ok)
)]

use zeroize::Zeroizing;

use super::*;
use crate::md::blocks::{add_id, blocks};
use crate::md::notelink::note_link;
use crate::md::render::{Kind, kind_of};
use crate::notes::index::{Form, Notes};
use crate::notes::model::{NoteText, lines};
use crate::notes::session::{Change, SaveError, Session};
use crate::screens::editor::Editor;
use crate::screens::editor::live::fragment_at;
use crate::screens::editor::suggest::{ID_FULL, ID_REFUSED};
use crate::screens::editor::view::{LIVE_MAX, View};
use crate::screens::pager::{History, Spot};
use crate::screens::shell::{ERROR_STYLE, Shell};
use crate::storage::vault::codec::MAX_BODY_BYTES;
use crate::ui::grid::Style;

/// Auto-lock and suspend: an editor with unsaved changes (its preview too) is saved
/// first, exactly as Ctrl+S would; if it is still unsaved afterwards, the
/// save was refused or failed and the edits are lost with the lock.
pub(super) fn save_before_lock(
    mode: &mut Mode,
    session: &mut Session,
    shell: &mut Shell,
    demo: bool,
) -> Edits {
    let Mode::Edit(e) = mode else {
        return Edits::None;
    };
    if !e.editor.is_dirty() {
        return Edits::None;
    }
    save(session, e, shell, demo);
    if e.editor.is_dirty() {
        Edits::Lost
    } else {
        Edits::Saved
    }
}

/// Follows a link clicked in the live editor (step LF3), as the viewer
/// does: a web link is the terminal's (Ctrl+click); an internal one moves
/// the cursor within this note, or opens its note live at its heading or
/// block once this note's changes are saved; a broken one says why.
/// Returns the mode to switch to, if another note opens.
pub(super) fn follow(
    notes: &Notes,
    e: &mut Editing,
    target: std::ops::Range<usize>,
    web: bool,
    form: Form,
    shell: &mut Shell,
) -> Option<Mode> {
    if web {
        e.editor.tell_web(target);
        return None;
    }
    // The text may have changed since the frame the click is on. A
    // Markdown link's path is decoded as the index decodes it (LK4).
    let written = e.editor.text().get(target)?;
    let target = match form {
        Form::Wiki => Zeroizing::new(written.to_owned()),
        Form::Markdown => note_link(written).filter(|l| !l.file)?.target,
    };
    let Target::Note(from) = e.target else {
        e.editor
            .tell("A new note's links work once Ctrl+S saved it.");
        return None;
    };
    match notes.resolve_as(from, &target, form) {
        Err(why) => {
            e.editor.tell(why.describe());
            None
        }
        Ok((note, fragment)) if note == from => {
            if let Some(at) = fragment.and_then(|f| fragment_at(e.editor.text(), &f)) {
                e.editor.jump_to(at);
            }
            None
        }
        Ok(_) if e.editor.is_dirty() => {
            e.editor.tell(SAVE_FIRST_LINK);
            None
        }
        Ok((note, fragment)) => {
            let mut mode = edit(notes, Target::Note(note), shell);
            if let Mode::Edit(next) = &mut mode {
                // This note, at its top line, for the viewer's Backspace.
                let top = e.view.top_line(e.editor.text());
                next.history = e.history.clone();
                next.history.push((from, Spot::Line(top)));
                if let Some(at) =
                    fragment.and_then(|f| fragment_at(notes.note(note).body.as_str(), &f))
                {
                    next.editor.jump_to(at);
                }
            }
            Some(mode)
        }
    }
}

/// Back from the viewer: the editor's screen starts as the viewer's did,
/// the note line `top` names on its row (`Pager::top_line`), instead of
/// jumping to the cursor; the cursor stays where it is, on screen or not.
pub(super) fn keep_screen(e: &mut Editing, top: Option<(u32, usize)>) {
    if let Some((line, row)) = top
        && let Some(at) = lines::start(e.editor.text(), line)
    {
        e.view.place(at, row);
    }
}

/// Opens the editor on `target`: a saved note's text, or an empty one. A
/// Markdown note opens live, its markup styled (decision 0045); a text
/// note, or one over `LIVE_MAX`, as written.
pub(super) fn edit(notes: &Notes, target: Target, shell: &mut Shell) -> Mode {
    let (body, own, title) = match &target {
        Target::Note(note) => {
            let note_ref = notes.note(*note);
            (note_ref.body.as_str(), Some(*note), note_ref.title.as_str())
        }
        Target::New { title, .. } => ("", None, title.as_str()),
    };
    let markdown = kind_of(title) == Kind::Markdown;
    match Editor::new(body) {
        Ok(mut editor) => Mode::Edit(Box::new(Editing {
            // For link suggestions into its own headings (decision 0075).
            editor: {
                editor.set_note(own, markdown);
                editor.set_live(markdown);
                if markdown && body.len() > LIVE_MAX {
                    editor.tell("Too large for live mode: shown as written.");
                }
                editor
            },
            view: if markdown {
                View::live()
            } else {
                View::default()
            },
            target,
            preview: None,
            history: History::new(),
        })),
        // The vault's own body limit makes this unreachable.
        Err(_) => {
            shell.print("That note is too large for the editor.", ERROR_STYLE);
            Mode::Shell
        }
    }
}

/// Ctrl+S: saves the editor's text through the session. The editor says
/// how it went; the full error, numbers included but never note text, goes
/// to the shell for after Ctrl+Q.
pub(super) fn save(session: &mut Session, e: &mut Editing, shell: &mut Shell, demo: bool) {
    if demo {
        e.editor
            .tell("Not saved: demo notes (--demo-notes-for-test) are never saved.");
        return;
    }
    let body = text(e.editor.text());
    let change = match &e.target {
        Target::Note(note) => Change::Body {
            note: *note,
            text: body,
        },
        Target::New { folder, title, .. } => Change::New {
            folder: text(folder),
            title: text(title),
            body,
        },
    };
    let result = session.save(change);
    let saved = result.as_ref().map_or_else(SaveError::is_saved, |()| true);
    if saved {
        e.editor.saved();
        if matches!(e.target, Target::New { .. }) {
            // A new note is pushed last; its type does not change.
            let note = session.notes().len() - 1;
            e.target = Target::Note(note);
            let markdown = kind_of(session.notes().note(note).title.as_str()) == Kind::Markdown;
            e.editor.set_note(Some(note), markdown);
        }
        shell.set_names(names(session.notes()));
    }
    match result {
        Ok(()) => e.editor.tell("Saved."),
        Err(err) => failed(&err, saved, e, shell),
    }
}

/// A save that did not go as planned: the full error, never note text,
/// to the shell for after Ctrl+Q, and a short notice in the editor.
pub(super) fn failed(err: &SaveError, saved: bool, e: &mut Editing, shell: &mut Shell) {
    shell.print(&err.to_string(), ERROR_STYLE);
    e.editor.tell(match err {
        SaveError::Changed => {
            "Not saved: vault.age changed on disk (synced?). Your edits are only \
             here and are lost when Crystal closes."
        }
        _ if saved => "Saved, with a warning: see the shell after Ctrl+Q.",
        _ => "Not saved: see the shell after Ctrl+Q for why.",
    });
}

/// A block of another note without an id was chosen in the link
/// suggestions (decision 0075): the new id goes into that note first,
/// through the same save as Ctrl+S, and only once it is saved does the
/// editor write the link. The block must still be in the saved text,
/// still without an id, and `add_id` must accept the result. The
/// editor's own text is not saved.
pub(super) fn link_block(session: &mut Session, e: &mut Editing, shell: &mut Shell, demo: bool) {
    let Some(request) = e.editor.take_block_request() else {
        return;
    };
    if demo {
        e.editor
            .tell("Not linked: demo notes (--demo-notes-for-test) are never saved.");
        return;
    }
    let notes = session.notes();
    // The editor never asks for its own note; refused all the same, as
    // saving it here would drop the editor's unsaved text.
    let own = matches!(e.target, Target::Note(note) if note == request.note);
    let markdown = |note: usize| kind_of(notes.note(note).title.as_str()) == Kind::Markdown;
    let with_id = (!own && request.note < notes.len() && markdown(request.note))
        .then(|| notes.note(request.note).body.as_str())
        .and_then(|body| {
            let block = blocks(body)
                .into_iter()
                .find(|block| block.text == request.block)?;
            add_id(body, &block, request.id())
        });
    let Some(with_id) = with_id else {
        e.editor.tell(ID_REFUSED);
        return;
    };
    if with_id.len() > MAX_BODY_BYTES {
        e.editor.tell(ID_FULL);
        return;
    }
    let result = session.save(Change::Body {
        note: request.note,
        text: NoteText::from_zeroizing(with_id),
    });
    let saved = result.as_ref().map_or_else(SaveError::is_saved, |()| true);
    let linked = saved && e.editor.link_block(&request);
    match result {
        Ok(()) if linked => e.editor.tell("Linked; the new ^id is saved in that note."),
        Ok(()) => e
            .editor
            .tell("The new ^id is saved in that note; the link changed, so it was not written."),
        Err(err) => failed(&err, saved, e, shell),
    }
}

/// `mv` and `rm`: saves `change` and says how it went in the shell. The
/// shell's completion learns the names again either way.
pub(super) fn save_from_shell(
    session: &mut Session,
    change: Change,
    shell: &mut Shell,
    demo: bool,
    done: &'static str,
) {
    if demo {
        shell.print(
            "Not saved: demo notes (--demo-notes-for-test) are never saved.",
            ERROR_STYLE,
        );
        return;
    }
    match session.save(change) {
        Ok(()) => shell.print(done, Style::PLAIN),
        Err(e) => shell.print(&e.to_string(), ERROR_STYLE),
    }
    shell.set_names(names(session.notes()));
}
