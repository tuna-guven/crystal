//! The unlocked session's loop: the shell, the search panel it draws
//! below its output and the editor it hands the screen to (decisions
//! 0033, 0045, 0087, 0092).
//!
//! Draw, wait, handle keys; a resize or resume redraws everything.
//! `search` alone opens the search panel until Esc, or Enter on a note
//! opens it in the editor; `edit` opens the editor until Ctrl+Q. In the
//! editor, Ctrl+S saves through the session; Ctrl+Q and Ctrl+E save first
//! too, then close or show the text rendered (the cursor's line on the
//! row it had) until Ctrl+E, `q` or Esc. Ends on `quit`, Ctrl+D, an exit
//! signal or a closed terminal, and locks on `lock` or after `AUTO_LOCK`
//! without a key or paste (decision 0048); Crystal's own clipboard is
//! wiped on the way out.

use std::error::Error;
use std::io::Write;
use std::time::Duration;

use zeroize::Zeroizing;

use crate::md::render::shown;
use crate::notes::index::Form;
use crate::notes::model::lines;
use crate::notes::session::{Change, Session};
use crate::notes::settings::Settings;
use crate::os::term::{Event, Idle, Signals, THEME_REPORTS_ON, TerminalGuard, WAKE_CHECK};
use crate::screens::commands::{self, Open};
use crate::screens::editor::view::{Click, View};
use crate::screens::editor::{Editor, EditorAction, UNSAVED};
use crate::screens::pager::{History, Pager, PagerAction};
use crate::screens::search_panel::{Action as SearchAction, Screen as SearchScreen};
use crate::screens::shell::keys::{Key, MouseEvent};
use crate::screens::shell::{self, Shell};
use crate::ui::clipboard::Clipboard;
use crate::ui::grid::Style;
use crate::ui::screen::{BACKGROUND_QUERY, Mouse, Screen};

const COPIED: &str = "Copied inside Crystal; it never leaves it.";
/// Ctrl+E in the preview, on a note reached by a link, while the editor
/// holds unsaved changes.
const SAVE_FIRST: &str =
    "Unsaved changes here: Ctrl+S saves them, then Ctrl+E edits the other note.";
/// A click on a link to another note in the live editor, while it holds
/// unsaved changes (step LF3).
const SAVE_FIRST_LINK: &str =
    "Unsaved changes here: Ctrl+S saves them, then a click follows the link.";

/// Auto-lock after this long without a key or paste, fixed (decision 0048).
pub const AUTO_LOCK: Duration = Duration::from_secs(5 * 60);

/// What has the screen.
enum Mode {
    Shell,
    /// `search` alone: the search panel (decisions 0087, 0092). Dropped
    /// on lock, which wipes its fields.
    Search(Box<SearchScreen>),
    Edit(Box<Editing>),
}

/// The note being edited.
enum Target {
    Note(usize),
    /// Created by `edit` (decision 0038): not in the vault until the
    /// first save. `title` is the stored one, `.txt` for text.
    New {
        folder: Zeroizing<String>,
        title: Zeroizing<String>,
        /// `folder/title`, for the top row.
        name: Zeroizing<String>,
    },
}

impl Target {
    /// Whether this is `note`, saved (a new note is no note yet).
    fn is(&self, note: usize) -> bool {
        matches!(self, Self::Note(n) if *n == note)
    }
}

/// A question the shell shows in place of its prompt (`Shell::ask`,
/// step QP3); its answer comes back as `Chosen` or `Cancelled`.
enum Question {
    /// `rm`: "Delete … for good?" Only Yes deletes; No is selected first.
    Remove(usize),
    /// `edit` of a missing note: "Create it?" Yes, selected first, opens
    /// the editor on a new Markdown note (decision 0038).
    Create {
        folder: Zeroizing<String>,
        title: Zeroizing<String>,
    },
}

/// What an answer does.
enum Reply {
    Delete(usize),
    Create {
        folder: Zeroizing<String>,
        title: Zeroizing<String>,
    },
    /// Nothing is done, and this is said.
    Declined(&'static str),
}

/// The answers to every question, Yes first.
const YES_NO: &[&str] = &["Yes", "No"];
const YES: usize = 0;
const NO: usize = 1;
const CREATE_QUESTION: &str = " does not exist. Create it?";

/// The answer to `question`: `chosen` is the answer's number, `None` for
/// Esc. Only Yes acts.
fn reply(question: Question, chosen: Option<usize>) -> Reply {
    match (question, chosen) {
        (Question::Remove(note), Some(YES)) => Reply::Delete(note),
        (Question::Remove(_), _) => Reply::Declined("Not deleted."),
        (Question::Create { folder, title }, Some(YES)) => Reply::Create { folder, title },
        (Question::Create { .. }, _) => Reply::Declined("Not created."),
    }
}

/// Carries out `reply`.
fn act(reply: Reply, mode: &mut Mode, session: &mut Session, shell: &mut Shell, demo: bool) {
    match reply {
        Reply::Delete(note) => {
            save_from_shell(session, Change::Remove { note }, shell, demo, "Deleted.");
        }
        // New notes are Markdown: the title is stored as typed, and
        // `edit` checked it against the vault's rules.
        Reply::Create { folder, title } => {
            let name = full_name(&folder, &title);
            let target = Target::New {
                folder,
                title,
                name,
            };
            *mode = edit(session.notes(), target, shell);
        }
        Reply::Declined(said) => shell.print(said, Style::PLAIN),
    }
}

/// The editor, its screen and, while Ctrl+E shows it, its preview.
struct Editing {
    editor: Editor,
    view: View,
    target: Target,
    preview: Option<Pager>,
    /// The notes left by following links before this one, for the
    /// viewer's Backspace (`Pager::with_history`).
    history: History,
}

/// Why a session ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// `quit`, an exit signal or a closed terminal: Crystal exits.
    Quit,
    /// The caller wipes the session and asks for the passphrase again
    /// (decision 0048).
    Lock(LockReason),
}

/// Why Crystal locked, for the lock screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockReason {
    /// The `lock` command.
    Command,
    /// No key or paste for `AUTO_LOCK`, and what became of unsaved edits.
    Idle(Edits),
    /// SIGTSTP: the caller stops the process after the lock.
    Suspended(Edits),
}

/// Unsaved edits when auto-lock fired.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edits {
    /// The editor was closed, or had nothing unsaved.
    None,
    /// Saved first, as Ctrl+S would.
    Saved,
    /// The save was refused or failed (or demo notes): they are gone.
    Lost,
}

/// Runs the session until the user leaves or locks. Crystal's clipboard
/// is wiped either way, and the pager and editor, which live in this
/// call, are dropped (wiped) when it returns. `demo`: the debug-only
/// `--demo-notes-for-test` notes are in memory, so nothing may be saved.
pub fn run(
    terminal: &mut TerminalGuard,
    signals: &Signals,
    shell: &mut Shell,
    session: &mut Session,
    demo: bool,
    idle: Duration,
) -> Result<Outcome, Box<dyn Error>> {
    let mut clipboard = Clipboard::default();
    let result = run_loop(
        terminal,
        signals,
        shell,
        session,
        demo,
        idle,
        &mut clipboard,
    );
    clipboard.wipe();
    result
}

fn run_loop(
    terminal: &mut TerminalGuard,
    signals: &Signals,
    shell: &mut Shell,
    session: &mut Session,
    demo: bool,
    idle: Duration,
    clipboard: &mut Clipboard,
) -> Result<Outcome, Box<dyn Error>> {
    let mut screen = Screen::new(terminal.size()?);
    // The terminal's background color, asked once, and its theme reports
    // on (mode 2031), so a theme switched meanwhile shows at once: both
    // arrive as `Theme` keys; a terminal that never answers keeps the
    // colors for dark backgrounds (decision 0079).
    terminal.output().write_all(BACKGROUND_QUERY)?;
    terminal.output().write_all(THEME_REPORTS_ON)?;
    let mut decoder = shell::keys::Decoder::new();
    let mut input = Zeroizing::new([0u8; 256]);
    let mut keys = Vec::new();
    let mut mode = Mode::Shell;
    // In memory only: every unlock starts from the defaults (decision 0078).
    let mut settings = Settings::default();
    // A question `rm` or `edit` asked, until the shell's panel is
    // answered. `keys.drain(..)` drops the keys left when the loop breaks.
    let mut question: Option<Question> = None;
    // The last key or paste; a resize does not count. Sleep counts, and a
    // changed system time cannot delay auto-lock (decision 0050).
    let mut last_input = Idle::start();
    // A SIGTSTP sent during the passphrase prompt was not acted on there.
    signals.forget_suspend();
    loop {
        // Mouse reports only while the editor (decision 0073) or its
        // preview (decision 0076) shows; never in the shell or the search.
        let mouse = match &mode {
            // Live mode shows heading markers under the mouse (step LF2).
            Mode::Edit(e) if e.preview.is_none() && !e.view.is_live() => Mouse::Buttons,
            Mode::Edit(_) => Mouse::Motion,
            Mode::Shell | Mode::Search(_) => Mouse::Off,
        };
        screen.frame(terminal.output(), mouse, |grid| {
            let notes = session.notes();
            match &mut mode {
                Mode::Shell => shell.draw(grid),
                // At the bottom, the shell's output above it, as the
                // question panel is (decision 0092).
                Mode::Search(search) => {
                    let rows = search.height(grid.area().height);
                    let area = shell.draw_above(grid, rows);
                    search.draw(grid, area, notes);
                }
                Mode::Edit(e) => match &mut e.preview {
                    Some(pager) => pager.draw(grid, notes, Some(e.editor.text()), settings),
                    None => {
                        let (name, _) = shown(match &e.target {
                            Target::Note(note) => notes.name(*note),
                            Target::New { name, .. } => name.as_str(),
                        });
                        e.view.draw(grid, &mut e.editor, name, settings);
                        // The link suggestions over it, named from the
                        // session's notes (borrowed, never copied).
                        e.view.draw_suggestions(grid, &e.editor, notes);
                        // The block menu over both (decision 0085).
                        e.view.draw_menu(grid, &e.editor);
                    }
                },
            }
        })?;
        let left = idle.saturating_sub(last_input.elapsed()).min(WAKE_CHECK);
        match terminal.wait(signals, &mut input[..], Some(left))? {
            Event::Exit => return Ok(Outcome::Quit),
            Event::Redraw => screen.redraw_all(terminal.size()?),
            // SIGTSTP: lock first, so the stopped process holds no notes;
            // the caller stops it (decision 0048).
            Event::Suspend => {
                let edits = save_before_lock(&mut mode, session, shell, demo);
                return Ok(Outcome::Lock(LockReason::Suspended(edits)));
            }
            Event::Timeout if idle_passed(last_input.elapsed(), idle) => {
                let edits = save_before_lock(&mut mode, session, shell, demo);
                return Ok(Outcome::Lock(LockReason::Idle(edits)));
            }
            Event::Timeout => {}
            Event::Keys(n) => {
                // A read that filled `input` has more bytes waiting.
                decoder.feed(&input[..n], n < input.len(), &mut keys);
                // The background's answer is no key the user pressed.
                keys.retain(|key| match key {
                    Key::Theme { light } => {
                        screen.set_light(*light);
                        false
                    }
                    _ => true,
                });
                if is_activity(&keys) {
                    last_input = Idle::start();
                } else if idle_passed(last_input.elapsed(), idle) {
                    // Only motion (or nothing) past the limit: lock now,
                    // so a stream of it cannot hold the lock off by never
                    // letting a wait end empty (decision 0076).
                    keys.clear();
                    let edits = save_before_lock(&mut mode, session, shell, demo);
                    return Ok(Outcome::Lock(LockReason::Idle(edits)));
                }
                for key in keys.drain(..) {
                    match &mut mode {
                        Mode::Shell => {
                            match shell.key(key) {
                                shell::Action::Nothing => {}
                                // The panel `ask` showed was answered.
                                shell::Action::Chosen(i) => {
                                    if let Some(asked) = question.take() {
                                        act(reply(asked, Some(i)), &mut mode, session, shell, demo);
                                    }
                                }
                                shell::Action::Cancelled => {
                                    if let Some(asked) = question.take() {
                                        act(reply(asked, None), &mut mode, session, shell, demo);
                                    }
                                }
                                shell::Action::Quit => return Ok(Outcome::Quit),
                                shell::Action::Lock => {
                                    return Ok(Outcome::Lock(LockReason::Command));
                                }
                                shell::Action::Command(words) => {
                                    match commands::run(
                                        session.notes(),
                                        &words,
                                        shell,
                                        &mut settings,
                                    ) {
                                        Some(Open::Search) => {
                                            mode = Mode::Search(Box::default());
                                        }
                                        Some(Open::Edit(note)) => {
                                            let target = Target::Note(note);
                                            mode = edit(session.notes(), target, shell);
                                        }
                                        Some(Open::Create { folder, title }) => {
                                            let name = full_name(&folder, &title);
                                            let asked = joined(&[&name, CREATE_QUESTION]);
                                            shell.ask(&asked, YES_NO, YES);
                                            question = Some(Question::Create { folder, title });
                                            // As for rm: the answer comes later.
                                            break;
                                        }
                                        Some(Open::Move {
                                            note,
                                            folder,
                                            title,
                                        }) => {
                                            let change = Change::Rename {
                                                note,
                                                folder: text(&folder),
                                                title: text(&title),
                                            };
                                            save_from_shell(session, change, shell, demo, "Moved.");
                                        }
                                        Some(Open::Remove(note)) => {
                                            let asked = [
                                                "Delete ",
                                                // Without `.txt`, as the
                                                // shell shows names (0038).
                                                shown(session.notes().name(note)).0,
                                                " for good? There is no trash: only a backup brings \
                                             it back.",
                                            ];
                                            shell.ask(&joined(&asked), YES_NO, NO);
                                            question = Some(Question::Remove(note));
                                            // The answer must come from a later
                                            // read, typed after the question was
                                            // seen: drop the rest of this batch
                                            // (a pasted "rm NAME⏎y⏎").
                                            break;
                                        }
                                        None => {}
                                    }
                                }
                            }
                        }
                        Mode::Search(search) => match search.key(key, session.notes()) {
                            SearchAction::Stay => {}
                            SearchAction::Close => mode = Mode::Shell,
                            // Live, as from `edit`.
                            SearchAction::Edit(note) => {
                                mode = edit(session.notes(), Target::Note(note), shell);
                            }
                        },
                        Mode::Edit(e) => {
                            if let Some(pager) = &mut e.preview {
                                let action = pager.key(key, session.notes());
                                let (top, history) = (pager.top_line(), pager.history().clone());
                                match action {
                                    PagerAction::Stay => {}
                                    // Ctrl+E on another note (a link or
                                    // Backspace led there): that note in
                                    // the editor, live, the history kept;
                                    // with unsaved changes, back here
                                    // first, so nothing is lost.
                                    PagerAction::Edit(note) if !e.target.is(note) => {
                                        if e.editor.is_dirty() {
                                            e.preview = None;
                                            e.editor.tell(SAVE_FIRST);
                                        } else {
                                            let target = Target::Note(note);
                                            mode = edit(session.notes(), target, shell);
                                            if let Mode::Edit(e) = &mut mode {
                                                keep_screen(e, top);
                                                e.history = history;
                                            }
                                        }
                                    }
                                    // Ctrl+E on the note being edited: back
                                    // to the editor, at what was being read.
                                    PagerAction::Edit(_) => {
                                        e.preview = None;
                                        e.history = history;
                                        keep_screen(e, top);
                                    }
                                    // q or Esc: to the shell, as from any
                                    // viewer; unsaved changes (a demo
                                    // note) go back to the editor first.
                                    PagerAction::Close if e.editor.is_dirty() => {
                                        e.preview = None;
                                        e.editor.tell(UNSAVED);
                                    }
                                    PagerAction::Close => mode = Mode::Shell,
                                    // The text previewed is the editor's,
                                    // unsaved; a note reached by a link is
                                    // its saved one.
                                    PagerAction::Copy(note) | PagerAction::CopyLine(note, _) => {
                                        let text = if e.target.is(note) {
                                            e.editor.text()
                                        } else {
                                            session.notes().note(note).body.as_str()
                                        };
                                        clipboard.set(match action {
                                            PagerAction::CopyLine(_, line) => {
                                                lines::numbered(text, line)
                                            }
                                            _ => text,
                                        });
                                        pager.tell(COPIED);
                                    }
                                }
                                continue;
                            }
                            // The cell, as the last frame drew it, to the
                            // text; a press must land on the text, a drag
                            // stops at its edge (decision 0073). The list
                            // of link suggestions, drawn over the text,
                            // comes first.
                            // Live mode first: a heading's marker, or a
                            // link to follow (steps LF2, LF3).
                            if let Key::Mouse { event, column, row } = key {
                                // The block menu (decision 0085) first: an
                                // open one takes the mouse, unless it
                                // passed it on (closed).
                                let hit = e.view.menu_at(e.editor.menu(), column, row);
                                if e.editor.menu_mouse(event, hit) {
                                    continue;
                                }
                                // A right click opens it in live mode,
                                // where a block may go; it is nothing else.
                                if event == MouseEvent::RightPress {
                                    let text = e.editor.text();
                                    let at = e.view.position_at(text, column, row, false);
                                    if let Some(at) = at.filter(|&at| e.view.menu_allowed(text, at))
                                    {
                                        e.editor.open_menu(at, (column, row));
                                    }
                                    continue;
                                }
                                match e.view.mouse(&e.editor, event, column, row) {
                                    Click::Taken => continue,
                                    Click::Fold { cursor } | Click::Jump { cursor } => {
                                        e.editor.jump_to(cursor);
                                        continue;
                                    }
                                    Click::Task { at } => {
                                        e.editor.toggle_task(at);
                                        continue;
                                    }
                                    Click::Link {
                                        target,
                                        web,
                                        markdown,
                                    } => {
                                        let form =
                                            if markdown { Form::Markdown } else { Form::Wiki };
                                        if let Some(next) =
                                            follow(session.notes(), e, target, web, form, shell)
                                        {
                                            mode = next;
                                        }
                                        continue;
                                    }
                                    Click::Editor => {}
                                }
                            }
                            let action = if let Key::Mouse { event, column, row } = key {
                                let clamp = event != MouseEvent::Press;
                                let at = e.view.position_at(e.editor.text(), column, row, clamp);
                                let entry = e.view.suggestion_at(column, row);
                                let now = std::time::Instant::now();
                                let action =
                                    e.editor.mouse_in(event, at, entry, now, session.notes());
                                // A drag or a double or triple click ends:
                                // its text into Crystal's clipboard.
                                if event == MouseEvent::Release {
                                    e.editor.copy_released(clipboard);
                                }
                                action
                            } else {
                                e.editor.key_in(key, clipboard, session.notes())
                            };
                            match action {
                                EditorAction::Stay => {}
                                EditorAction::Close => mode = Mode::Shell,
                                // Leaving saves first; a failed save stays
                                // (Ctrl+Q right after closes).
                                EditorAction::SaveAndClose => {
                                    save(session, e, shell, demo);
                                    if e.editor.is_dirty() {
                                        e.editor.tell(UNSAVED);
                                    } else {
                                        mode = Mode::Shell;
                                    }
                                }
                                EditorAction::View => {
                                    // Demo notes are never saved: shown
                                    // unsaved.
                                    if e.editor.is_dirty() && !demo {
                                        save(session, e, shell, demo);
                                    }
                                    // The cursor's line, numbered as the
                                    // viewer numbers lines, on the row it
                                    // had: no jump.
                                    let text = e.editor.text();
                                    let cursor = e.editor.cursor();
                                    let start = text[..cursor].rfind('\n').map_or(0, |i| i + 1);
                                    let line = lines::count(&text[..start]) + 1;
                                    let row = e.view.line_row(text, cursor).unwrap_or(0);
                                    match e.target {
                                        _ if e.editor.is_dirty() && !demo => {}
                                        Target::Note(note) => {
                                            let history = e.history.clone();
                                            let pager = Pager::preview(note, line, row);
                                            e.preview = Some(pager.with_history(history));
                                        }
                                        Target::New { .. } => e.editor.tell(
                                            "A new note is shown rendered once Ctrl+S saved it.",
                                        ),
                                    }
                                }
                                EditorAction::Save => save(session, e, shell, demo),
                                EditorAction::LinkBlock => link_block(session, e, shell, demo),
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Whether `keys` hold off auto-lock: any key, paste, click or wheel, but
/// not the mouse moving with no button held, or a mouse left over the
/// window would keep the vault unlocked (decision 0076). Bytes that
/// decode to nothing (a dropped report, the start of a sequence) do not
/// count either.
fn is_activity(keys: &[Key]) -> bool {
    keys.iter().any(|key| {
        !matches!(
            key,
            Key::Mouse {
                event: MouseEvent::Move,
                ..
            }
        )
    })
}

/// Whether `idle_for` without activity reaches the auto-lock limit.
fn idle_passed(idle_for: Duration, idle: Duration) -> bool {
    idle_for >= idle
}
mod editing;
mod names;

use editing::{edit, follow, keep_screen, link_block, save, save_before_lock, save_from_shell};
pub use names::names;
use names::{full_name, joined, text};

#[cfg(test)]
mod tests {
    use super::*;

    /// Only the mouse moving with no button held, or nothing decoded, is
    /// not activity (decision 0076).
    #[test]
    fn moving_the_mouse_is_not_activity() {
        let at = |event| Key::Mouse {
            event,
            column: 3,
            row: 4,
        };
        assert!(!is_activity(&[]));
        assert!(!is_activity(&[at(MouseEvent::Move), at(MouseEvent::Move)]));
        assert!(is_activity(&[Key::Char('a')]));
        assert!(is_activity(&[at(MouseEvent::Move), Key::Down]));
        // Past the limit, input without activity locks at once.
        let limit = Duration::from_secs(3);
        assert!(idle_passed(limit, limit));
        assert!(!idle_passed(limit - Duration::from_millis(1), limit));
        for event in [
            MouseEvent::Press,
            MouseEvent::Drag,
            MouseEvent::Release,
            MouseEvent::WheelUp,
            MouseEvent::WheelDown,
        ] {
            assert!(is_activity(&[at(MouseEvent::Move), at(event)]), "{event:?}");
        }
    }

    /// Completion offers the shown names (decision 0038) and the tags
    /// with their `#` (decision 0087).
    #[test]
    fn completion_names_are_shown_names() {
        use crate::notes::index::tests::{note, notes};
        let n = notes(vec![
            note(1, "work", "todo.txt", ""),
            note(2, "", "plan", "#b/c #A"),
        ]);
        let all = names(&n);
        let shown = |list: &[Zeroizing<String>]| -> Vec<String> {
            list.iter().map(|s| s.to_string()).collect()
        };
        assert_eq!(shown(&all.notes), ["work/todo", "plan"]);
        assert_eq!(shown(&all.tags), ["#A", "#b", "#b/c"]);
    }

    fn create() -> Question {
        Question::Create {
            folder: Zeroizing::new("work".to_owned()),
            title: Zeroizing::new("plan".to_owned()),
        }
    }

    /// Only Yes deletes or creates; No, Esc (`None`) and a number past the
    /// answers decline (step QP3).
    #[test]
    fn answers_to_questions() {
        assert_eq!(YES_NO[YES], "Yes");
        assert_eq!(YES_NO[NO], "No");
        assert!(matches!(
            reply(Question::Remove(3), Some(YES)),
            Reply::Delete(3)
        ));
        for no in [Some(NO), None, Some(7)] {
            assert!(matches!(
                reply(Question::Remove(3), no),
                Reply::Declined("Not deleted.")
            ));
            assert!(matches!(
                reply(create(), no),
                Reply::Declined("Not created.")
            ));
        }
        match reply(create(), Some(YES)) {
            Reply::Create { folder, title } => {
                assert_eq!((folder.as_str(), title.as_str()), ("work", "plan"));
            }
            _ => panic!("Yes did not create"),
        }
    }
}
