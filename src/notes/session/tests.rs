//! Tests of `session` (`super`), in a file of their own so
//! the code file stays short (step AR10).

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

use super::*;
use crate::startup::init;
use crate::startup::unlock;
use crate::storage::crypto::Passphrase;
use crate::storage::vault::atomic::FailAt;
use crate::storage::vault::{DataDir, VaultName};

fn text(s: &str) -> NoteText {
    NoteText::from_zeroizing(Zeroizing::new(s.to_owned()))
}

fn name() -> VaultName {
    VaultName::new("diary".into()).unwrap()
}

fn pass() -> Passphrase {
    Passphrase::new(Zeroizing::new(b"pw".to_vec())).unwrap()
}

/// A private HOME with a vault made by `crystal init`'s own code.
fn home(test: &str) -> PathBuf {
    let home = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/unit-session")
        .join(test);
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(&home).unwrap();
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
    let data = DataDir::create(Some(home.as_os_str())).unwrap();
    let state = StateDir::open_or_create(Some(home.as_os_str())).unwrap();
    let plan = init::plan(&data, &name()).unwrap();
    init::create(plan, &name(), &pass(), &data, &state).unwrap();
    home
}

fn open(home: &Path) -> Session {
    let data = DataDir::open(Some(home.as_os_str())).unwrap();
    let state = StateDir::open_or_create(Some(home.as_os_str())).unwrap();
    let dir = unlock::open_vault_dir(&data, &name()).unwrap();
    let u = unlock::unlock(&dir, &name(), pass(), &state).unwrap();
    let notes = Notes::new(u.contents);
    Session::new(dir, state, u.recipient, u.stamp, notes)
}

fn vault(home: &Path) -> PathBuf {
    home.join(".crystal/diary")
}

fn new_note(title: &str, body: &str) -> Change {
    Change::New {
        folder: text(""),
        title: text(title),
        body: text(body),
    }
}

#[test]
fn saves_and_reopens() {
    let home = home("saves");
    let mut s = open(&home);
    let generation = s.notes().contents.generation;
    s.save(new_note("plan", "first")).unwrap();
    s.save(Change::Body {
        note: 0,
        text: text("second"),
    })
    .unwrap();
    assert_eq!(s.notes().name(0), "plan", "indexes rebuilt");

    let s = open(&home);
    assert_eq!(s.notes().len(), 1);
    assert_eq!(s.notes().note(0).body.as_str(), "second");
    assert_eq!(s.notes().contents.generation, generation + 2);
    let counter = Counter::Vault(s.notes().contents.vault_id);
    assert_eq!(
        generation::load(s.state.fd(), counter).unwrap(),
        Some(generation + 2),
        "the rollback counter follows each save"
    );
}

/// Syncthing (or a second Crystal) replaced vault.age: the save is
/// refused, nothing is written (not even a due VERSION 2), and memory
/// is as before.
#[test]
fn refuses_to_replace_a_vault_that_changed_on_disk() {
    let home = home("changed");
    let mut s = open(&home);
    let version = vault(&home).join("VERSION");
    fs::write(&version, "1\n").unwrap();
    s.vault_dir.set_version(1);
    let file = vault(&home).join("vault.age");
    let bytes = fs::read(&file).unwrap();
    // The same bytes, written anew: a new version of the file all the
    // same (Syncthing replaces files by renaming a copy).
    fs::write(vault(&home).join("synced"), &bytes).unwrap();
    fs::rename(vault(&home).join("synced"), &file).unwrap();

    let e = s.save(new_note("plan", "text")).unwrap_err();
    assert!(matches!(e, SaveError::Changed), "{e}");
    assert!(!e.is_saved());
    assert_eq!(s.notes().len(), 0);
    assert_eq!(fs::read(&file).unwrap(), bytes, "vault.age untouched");
    assert_eq!(
        fs::read_to_string(&version).unwrap(),
        "1\n",
        "VERSION untouched"
    );
}

/// A failed write changes nothing on disk or in memory; the save can be
/// tried again.
#[test]
fn a_failed_write_undoes_the_change_in_memory() {
    let home = home("failed");
    let mut s = open(&home);
    s.save(new_note("plan", "kept")).unwrap();
    let generation = s.notes().contents.generation;
    let bytes = fs::read(vault(&home).join("vault.age")).unwrap();
    for step in [Step::Write, Step::Fsync, Step::Rename] {
        let _fail = FailAt::arm_for(step, "vault.age");
        let change = Change::Body {
            note: 0,
            text: text("lost"),
        };
        assert!(
            matches!(s.save(change), Err(SaveError::Write(_))),
            "{step:?}"
        );
        assert_eq!(s.notes().note(0).body.as_str(), "kept");
        assert_eq!(s.notes().contents.generation, generation);
        assert_eq!(fs::read(vault(&home).join("vault.age")).unwrap(), bytes);
    }
    let _fail = FailAt::arm_for(Step::Write, "vault.age");
    assert!(s.save(new_note("other", "")).is_err());
    assert_eq!(s.notes().len(), 1, "the new note is gone again");
    drop(_fail);
    s.save(Change::Body {
        note: 0,
        text: text("saved"),
    })
    .unwrap();
    assert_eq!(open(&home).notes().note(0).body.as_str(), "saved");
}

/// The directory sync fails after the rename: the vault is saved, and
/// the change stays in memory. The rollback counter stays behind, so a
/// power loss that undid the rename is not taken for a rollback.
#[test]
fn a_failed_directory_sync_is_saved_with_a_warning() {
    let home = home("dirfsync");
    let mut s = open(&home);
    let counter = Counter::Vault(s.notes().contents.vault_id);
    let before = generation::load(s.state.fd(), counter).unwrap();
    let e = {
        let _fail = FailAt::arm_for(Step::DirFsync, "vault.age");
        s.save(new_note("plan", "on disk")).unwrap_err()
    };
    assert!(e.is_saved(), "{e}");
    assert!(e.to_string().contains("counter was not updated"), "{e}");
    assert_eq!(generation::load(s.state.fd(), counter).unwrap(), before);
    assert_eq!(s.notes().len(), 1);
    // The stamp follows the new file, so the next save is not refused.
    s.save(Change::Body {
        note: 0,
        text: text("again"),
    })
    .unwrap();
    assert_eq!(open(&home).notes().note(0).body.as_str(), "again");
}

/// A directory whose VERSION says 1 gets VERSION 2 before vault.age;
/// if vault.age then fails, VERSION 2 with the old vault still opens.
#[test]
fn writes_version_before_the_first_format_2_vault() {
    let home = home("version");
    let version = vault(&home).join("VERSION");
    let mut s = open(&home);
    fs::write(&version, "1\n").unwrap();
    s.vault_dir.set_version(1);
    {
        let _fail = FailAt::arm_for(Step::Write, "vault.age");
        assert!(s.save(new_note("plan", "")).is_err());
    }
    assert_eq!(
        fs::read_to_string(&version).unwrap(),
        "2\n",
        "VERSION first"
    );
    assert_eq!(open(&home).notes().len(), 0, "the old vault opens");
    s.save(new_note("plan", "")).unwrap();
    assert_eq!(open(&home).notes().len(), 1);
}

/// `mv` saves the new name and the rewritten links together; a failed
/// write undoes both in memory.
#[test]
fn renames_with_its_links_and_undoes_both() {
    let home = home("rename");
    let mut s = open(&home);
    s.save(new_note("plan", "")).unwrap();
    s.save(new_note("index", "See [[plan|the plan]].")).unwrap();
    let rename = || Change::Rename {
        note: 0,
        folder: text("work"),
        title: text("goals"),
    };
    {
        let _fail = FailAt::arm_for(Step::Write, "vault.age");
        assert!(s.save(rename()).is_err());
    }
    assert_eq!(s.notes().name(0), "plan");
    assert_eq!(s.notes().note(1).body.as_str(), "See [[plan|the plan]].");
    s.save(rename()).unwrap();

    let s = open(&home);
    assert_eq!(s.notes().name(0), "work/goals");
    assert_eq!(s.notes().note(1).body.as_str(), "See [[goals|the plan]].");
}

/// A new note whose title another note has: bare links to that note
/// get its full name in the same save, so they stay unambiguous; a
/// failed write undoes both.
#[test]
fn a_new_note_keeps_links_unambiguous_and_undoes_both() {
    let home = home("new_relink");
    let mut s = open(&home);
    s.save(Change::New {
        folder: text("a"),
        title: text("plan"),
        body: text(""),
    })
    .unwrap();
    s.save(new_note("index", "See [[plan]].")).unwrap();
    let second = || Change::New {
        folder: text("b"),
        title: text("plan"),
        body: text(""),
    };
    {
        let _fail = FailAt::arm_for(Step::Write, "vault.age");
        assert!(s.save(second()).is_err());
    }
    assert_eq!(s.notes().len(), 2);
    assert_eq!(s.notes().note(1).body.as_str(), "See [[plan]].");
    s.save(second()).unwrap();

    let s = open(&home);
    assert_eq!(s.notes().len(), 3);
    assert_eq!(s.notes().note(1).body.as_str(), "See [[a/plan]].");
}

/// `rm` deletes the note in one save; a failed write puts it back.
#[test]
fn removes_and_undoes_a_failed_removal() {
    let home = home("remove");
    let mut s = open(&home);
    s.save(new_note("a", "first")).unwrap();
    s.save(new_note("b", "second")).unwrap();
    {
        let _fail = FailAt::arm_for(Step::Write, "vault.age");
        assert!(s.save(Change::Remove { note: 0 }).is_err());
    }
    assert_eq!(s.notes().len(), 2);
    assert_eq!(
        s.notes().note(0).body.as_str(),
        "first",
        "back in its place"
    );
    s.save(Change::Remove { note: 0 }).unwrap();
    assert!(matches!(
        s.save(Change::Remove { note: 5 }),
        Err(SaveError::NoSuchNote)
    ));

    let s = open(&home);
    assert_eq!(s.notes().len(), 1);
    assert_eq!(s.notes().name(0), "b");
}

/// What memory holds, to compare: the generation and every note's
/// name and text, in order.
fn snapshot(s: &Session) -> (u64, Vec<(String, String)>) {
    let notes = s.notes();
    let all = (0..notes.len())
        .map(|i| {
            (
                notes.name(i).to_owned(),
                notes.note(i).body.as_str().to_owned(),
            )
        })
        .collect();
    (notes.contents.generation, all)
}

const FOLDERS: [&str; 2] = ["", "work"];
const TITLES: [&str; 4] = ["plan", "Plan", "index", "goals"];
const BODIES: [&str; 4] = ["", "See [[plan]].", "[[goals|g]], [[work/plan]]", "x"];
const STEPS: [Step; 7] = [
    Step::Sweep,
    Step::Random,
    Step::Open,
    Step::Write,
    Step::Fsync,
    Step::Rename,
    Step::DirFsync,
];

/// One change from four small numbers, or None when it would make a
/// name the shell refuses (taken, ignoring case) or there is no note.
fn change(s: &Session, (kind, a, b, c): (u8, usize, usize, usize)) -> Option<Change> {
    let notes = s.notes();
    let (folder, title) = (FOLDERS[a % 2], TITLES[b % 4]);
    if kind == 0 {
        return (!notes.exists(folder, title)).then(|| Change::New {
            folder: text(folder),
            title: text(title),
            body: text(BODIES[c % 4]),
        });
    }
    let note = a.checked_rem(notes.len())?;
    Some(match kind {
        1 if notes.exists(folder, title) => return None,
        1 => Change::Rename {
            note,
            folder: text(folder),
            title: text(title),
        },
        2 => Change::Body {
            note,
            text: text(BODIES[c % 4]),
        },
        _ => Change::Remove { note },
    })
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(32))]

    /// Any changes, each save failing at any step of any write or
    /// not at all: a save that reports nothing saved left memory and
    /// vault.age exactly as they were; any other leaves memory equal
    /// to what a fresh unlock reads.
    #[test]
    fn memory_always_matches_the_vault(
        ops in proptest::collection::vec(
            ((0..4u8, 0..8usize, 0..8usize, 0..8usize), 0..14usize),
            1..7,
        ),
    ) {
        let home = home("prop");
        let file = vault(&home).join("vault.age");
        let mut s = open(&home);
        for (op, fail) in ops {
            let Some(change) = change(&s, op) else { continue };
            let (before, bytes) = (snapshot(&s), fs::read(&file).unwrap());
            let result = {
                // Armed for every file: the counter's write fails too.
                let _fail = STEPS.get(fail).map(|&step| FailAt::arm(step));
                s.save(change)
            };
            match result {
                Err(e) if !e.is_saved() => {
                    proptest::prop_assert_eq!(&snapshot(&s), &before, "{}", e);
                    proptest::prop_assert_eq!(fs::read(&file).unwrap(), bytes);
                }
                _ => proptest::prop_assert_eq!(snapshot(&open(&home)), snapshot(&s)),
            }
        }
    }
}

// ---- Phase 5 acceptance: no note text in memory after lock ----

/// The canary, XOR-masked at compile time: the plain text exists only
/// where the code under test puts it, never in the search itself.
const MASK: u8 = 0x5a;
const CANARY_MASKED: [u8; 23] = {
    let plain = *b"crystal-canary-7d41e9b3";
    let mut masked = [0; 23];
    let mut i = 0;
    while i < plain.len() {
        masked[i] = plain[i] ^ MASK;
        i += 1;
    }
    masked
};

fn canary() -> Zeroizing<String> {
    let mut text = Zeroizing::new(String::with_capacity(CANARY_MASKED.len()));
    for b in CANARY_MASKED {
        text.push(char::from(b ^ MASK));
    }
    text
}

/// Where in this process's writable memory (heap, anonymous mappings,
/// stacks, the binary's data) `masked` (XORed with `MASK`) is, read through
/// /proc/self/mem: a page that went away in the meantime is an error
/// to skip, never a crash. Read-only mappings (the code, constants)
/// are skipped: nothing can be written there.
fn in_memory(masked: &[u8]) -> Option<String> {
    use std::os::unix::fs::FileExt;
    let maps = fs::read_to_string("/proc/self/maps").unwrap();
    let mem = fs::File::open("/proc/self/mem").expect(
        "cannot open /proc/self/mem: this process is non-dumpable (run through \
             no_note_text_in_memory_after_lock, which starts a fresh one)",
    );
    let needle = masked.len();
    let mut buf = vec![0u8; 1 << 20];
    let mut found = None;
    'regions: for line in maps.lines() {
        let mut fields = line.split_whitespace();
        let (Some(range), Some(perms)) = (fields.next(), fields.next()) else {
            continue;
        };
        if !perms.starts_with("rw") || line.contains("[vvar") || line.contains("[vsyscall]") {
            continue;
        }
        let (start, end) = range.split_once('-').unwrap();
        let (start, end) = (
            u64::from_str_radix(start, 16).unwrap(),
            u64::from_str_radix(end, 16).unwrap(),
        );
        let mut at = start;
        while at < end {
            let n = usize::try_from(end - at)
                .unwrap_or(usize::MAX)
                .min(buf.len());
            if mem.read_exact_at(&mut buf[..n], at).is_err() {
                break;
            }
            let hit = buf[..n]
                .windows(needle)
                .position(|w| w.iter().zip(masked).all(|(&b, &m)| b ^ MASK == m));
            if let Some(offset) = hit {
                found = Some(format!("{line} (+{:#x})", at - start + offset as u64));
                break 'regions;
            }
            if n <= needle {
                break;
            }
            // Overlap the next read, so a canary across two reads is found.
            at += (n - (needle - 1)) as u64;
        }
    }
    zeroize::Zeroize::zeroize(&mut buf);
    found
}

/// Crystal's parts, used as a session uses them, in this process: a
/// vault with a note holding the canary (in its title, its text, a
/// heading, a tag and a link), saved; the shell's completion names,
/// `search --text CANARY` typed into the shell (line, history, output);
/// the pager's rendering; the search panel (the canary in all three
/// fields at once); the editor, typed into (its link suggestions
/// open on the canary's note, its headings and its blocks, drawn and
/// taken, a new block id saved into that note), and Crystal's clipboard
/// filled from it. Then what `lock` does (decision 0048), step by step
/// as `app::run` and `startup::run_unlocked` (src/startup/mod.rs) do
/// it: the editor, pager, search screen and grid dropped, the clipboard
/// wiped, the shell dropped, the session ended with only its directory
/// handles kept. Afterwards no writable byte
/// of the process holds the canary, nor the vault key's text form.
/// Run by `no_note_text_in_memory_after_lock` in a fresh, dumpable
/// process: Crystal itself is non-dumpable, so even it cannot open its
/// own /proc/self/mem. What the scan cannot see is in
/// docs/development/testing.md ("Canary scan").
#[test]
#[ignore = "run by no_note_text_in_memory_after_lock, in a fresh process"]
fn canary_child_lock_leaves_no_note_text() {
    use crate::screens::commands;
    use crate::screens::editor::Editor;
    use crate::screens::editor::view::View;
    use crate::screens::pager::Pager;
    use crate::screens::shell::Shell;
    use crate::screens::shell::keys::Key;
    use crate::ui::clipboard::Clipboard;
    use crate::ui::grid::Grid;

    assert!(fs::File::open("/proc/self/mem").is_ok(), "not dumpable");
    let home = home("canary");
    let mut session = open(&home);
    let dirs = {
        let canary = canary();
        let mut body = Zeroizing::new(String::new());
        for part in [
            "# Plan ",
            &canary,
            "\n\nText ",
            &canary,
            " #t",
            &canary,
            " [[",
            &canary,
            "]]\n",
        ] {
            body.push_str(part);
        }
        // The title too, so the name index and the shell's completion
        // names hold the canary.
        session.save(new_note(&canary, &body)).unwrap();

        // The shell as in startup::run_unlocked (src/startup/mod.rs): the
        // names for completion, then
        // `search --text CANARY` typed key by key, so the line editor, the
        // history and the command's words hold it; Up recalls it into
        // the line again.
        let mut shell = Shell::new(&name());
        shell.set_names(crate::screens::app::names(session.notes()));
        for c in "search --text ".chars().chain(canary.chars()) {
            shell.key(Key::Char(c));
        }
        let crate::screens::shell::Action::Command(words) = shell.key(Key::Enter) else {
            panic!("search was not a command");
        };
        commands::run(
            session.notes(),
            &words,
            &mut shell,
            &mut crate::notes::settings::Settings::default(),
        );
        shell.key(Key::Up);
        let mut grid = Grid::new(80, 24);
        shell.draw(&mut grid);

        let mut pager = Pager::open(0);
        pager.draw(
            &mut grid,
            session.notes(),
            None,
            crate::notes::settings::Settings::default(),
        );

        // The search panel as app::run drives it (decisions 0087, 0092),
        // under the shell's output: the canary typed into Text, then
        // into Tags (Enter picks the tag it names part of, listing its
        // note), then into Linked as the note's name, so all three
        // fields hold it at once; each drawn.
        let mut search = crate::screens::search_panel::Screen::new();
        let notes = session.notes();
        let draw = |search: &mut crate::screens::search_panel::Screen,
                    shell: &mut Shell,
                    grid: &mut Grid| {
            let area = shell.draw_above(grid, search.height(24));
            search.draw(grid, area, notes);
        };
        for c in canary.chars() {
            search.key(Key::Char(c), notes);
        }
        draw(&mut search, &mut shell, &mut grid);
        search.key(Key::Tab, notes);
        for c in canary.chars() {
            search.key(Key::Char(c), notes);
        }
        draw(&mut search, &mut shell, &mut grid);
        search.key(Key::Enter, notes);
        draw(&mut search, &mut shell, &mut grid);
        search.key(Key::Tab, notes);
        for c in canary.chars() {
            search.key(Key::Char(c), notes);
        }
        draw(&mut search, &mut shell, &mut grid);

        // The editor as app::run drives it, with link suggestions:
        // `[[` and the canary open the list on the canary's note; it is
        // drawn, and Enter links the note, so its name is copied into
        // the text.
        let mut clipboard = Clipboard::default();
        let mut editor = Editor::new(&body).unwrap();
        let mut view = View::default();
        // On a new first line, so `# Plan …` stays a heading.
        editor.key_in(Key::Enter, &mut clipboard, session.notes());
        editor.key_in(Key::Up, &mut clipboard, session.notes());
        for c in "[[".chars().chain(canary.chars()) {
            editor.key_in(Key::Char(c), &mut clipboard, session.notes());
        }
        assert!(editor.suggestions().is_some(), "the list is open");
        view.draw(
            &mut grid,
            &mut editor,
            "plan",
            crate::notes::settings::Settings::default(),
        );
        view.draw_suggestions(&mut grid, &editor, session.notes());
        editor.key_in(Key::Enter, &mut clipboard, session.notes());
        // `[[#` scans the text's own headings (the canary is in its
        // heading) into the list, which Enter takes.
        for c in " [[#".chars() {
            editor.key_in(Key::Char(c), &mut clipboard, session.notes());
        }
        assert!(editor.suggestions().is_some(), "the heading list is open");
        view.draw(
            &mut grid,
            &mut editor,
            "plan",
            crate::notes::settings::Settings::default(),
        );
        view.draw_suggestions(&mut grid, &editor, session.notes());
        editor.key_in(Key::Enter, &mut clipboard, session.notes());
        // `[[CANARY#^Text` lists the canary note's blocks (the editor
        // is not set to that note, so it is another); its paragraph
        // holds the canary and has no id. Enter asks for a new id,
        // saved into that note as app::link_block does: `add_id`'s
        // copy, the save, the link.
        for c in " [[".chars().chain(canary.chars()).chain("#^Text".chars()) {
            editor.key_in(Key::Char(c), &mut clipboard, session.notes());
        }
        assert!(editor.suggestions().is_some(), "the block list is open");
        view.draw(
            &mut grid,
            &mut editor,
            "plan",
            crate::notes::settings::Settings::default(),
        );
        view.draw_suggestions(&mut grid, &editor, session.notes());
        let action = editor.key_in(Key::Enter, &mut clipboard, session.notes());
        assert_eq!(action, crate::screens::editor::EditorAction::LinkBlock);
        let request = editor.take_block_request().unwrap();
        let with_id = {
            let body = session.notes().note(request.note).body.as_str();
            let block = crate::md::blocks::blocks(body)
                .into_iter()
                .find(|block| block.text == request.block)
                .unwrap();
            crate::md::blocks::add_id(body, &block, request.id()).unwrap()
        };
        session
            .save(Change::Body {
                note: request.note,
                text: NoteText::from_zeroizing(with_id),
            })
            .unwrap();
        assert!(editor.link_block(&request), "the link is written");
        editor.key_in(Key::Ctrl('a'), &mut clipboard, session.notes());
        editor.key_in(Key::Ctrl('c'), &mut clipboard, session.notes());
        view.draw(
            &mut grid,
            &mut editor,
            "plan",
            crate::notes::settings::Settings::default(),
        );
        assert!(
            in_memory(&CANARY_MASKED).is_some(),
            "the scan finds a live canary"
        );

        // What lock does.
        drop((editor, view, pager, search, grid));
        clipboard.wipe();
        drop(clipboard);
        drop(shell);
        drop(words);
        session.into_dirs()
    };
    if let Some(at) = in_memory(&CANARY_MASKED) {
        panic!("note text left in memory after lock: {at}");
    }
    // The vault key's text form (`AGE-SECRET-KEY-PQ-1…`, decision 0093,
    // docs/design/leakage.md):
    // unlock parsed it from identity.age and wiped it. The test opens
    // identity.age itself and keeps only a masked copy to look for.
    let masked_key: Vec<u8> = {
        let sealed = fs::read(vault(&home).join("identity.age")).unwrap();
        let key = crate::storage::crypto::decrypt_with_passphrase(&sealed, &pass()).unwrap();
        assert!(key.starts_with(b"AGE-SECRET-KEY-PQ-1"));
        key.iter().map(|b| b ^ MASK).collect()
    };
    if let Some(at) = in_memory(&masked_key) {
        panic!("the vault key's text left in memory: {at}");
    }
    drop(dirs);
}

/// Phase 5 acceptance (docs/development/testing.md, "Canary scan"):
/// runs `canary_child_lock_leaves_no_note_text` in a fresh process of
/// this test binary, alone: dumpable (no hardening test runs there),
/// so it can read its own /proc/self/mem.
#[test]
fn no_note_text_in_memory_after_lock() {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "notes::session::tests::canary_child_lock_leaves_no_note_text",
        ])
        .args(["--ignored", "--test-threads=1", "--nocapture"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("1 passed"), "{text}");
}
