//! Debug builds only (`cfg(debug_assertions)`): the hooks the tests in
//! tests/ drive through the binary: demo notes, the prompt's length, the
//! sandbox checks (docs/design/sandboxing.md, section 9) and the abrupt
//! exits. A release build compiles none of this, and `cli` accepts none
//! of the flags that reach it.

use std::error::Error;
use std::os::fd::AsFd;

use super::cli;
use crate::notes::model;
use crate::os::{harden, term};
use crate::storage::vault;

/// Debug builds only: notes for the tests through the binary, in memory
/// only (`--demo-notes-for-test`). One of them is hostile; `links` holds
/// one clickable link and two refused ones (decision 0054); `todo` is a
/// text note, which `edit` no longer creates (decision 0038).
#[cfg(debug_assertions)]
pub(super) fn demo_notes_for_test(contents: &mut vault::codec::VaultContents) {
    let text = |s: &str| model::NoteText::from_zeroizing(zeroize::Zeroizing::new(s.to_owned()));
    let notes = [
        (
            "",
            "welcome",
            "# Welcome\n\nSee [[guide#Keys]] and #demo.\n\nsecret-demo-text",
        ),
        ("docs", "guide", "# Guide\n\n## Keys\n\nPress q. ^keys"),
        (
            "",
            "hostile",
            "a\u{1b}]52;c;ZXZpbA==\u{7}b \u{1b}[2J \u{202E}z",
        ),
        (
            "",
            "links",
            "# Links\n\n[good](https://example.org/ok) and \
             [bad](https://example.org/&#27;]8;;https://evil.example&#7;) and \
             [local](file:///etc/passwd)",
        ),
        ("", "todo.txt", ""),
    ];
    for (i, (folder, title, body)) in notes.into_iter().enumerate() {
        contents.notes.push(model::Note {
            id: model::NoteId::from_bytes([u8::try_from(i).unwrap_or(0) + 1; 16]),
            folder: text(folder),
            title: text(title),
            created: 0,
            modified: 0,
            body: text(body),
        });
    }
}

/// Debug builds only: the prompt tests check the length of what was
/// entered. Never the content.
#[cfg(debug_assertions)]
#[expect(clippy::disallowed_macros, reason = "debug-only test output, a number")]
pub(super) fn print_len_for_test(len: usize) {
    println!("len={len}");
}

/// Debug builds only: enter the sandbox (or Landlock alone, for the
/// `landlock-*` checks) as before a real unlock, try the one forbidden
/// action `check` names and print the outcome (tests/sandbox.rs;
/// docs/design/sandboxing.md, section 9). The parent's pid is read
/// first: `getppid` is not allowed inside the sandbox.
#[cfg(debug_assertions)]
pub(super) fn sandbox_check_for_test(
    check: cli::SandboxCheck,
    vault_dir: &vault::vault_dir::VaultDir,
    state_dir: &vault::StateDir,
    mut terminal: term::TerminalGuard,
    signals: &term::Signals,
) -> Result<(), Box<dyn Error>> {
    let parent = rustix::process::getppid();
    let (vault, state) = (vault_dir.fd().as_fd(), state_dir.fd().as_fd());
    if check.landlock_only() {
        harden::enter_landlock_only_for_test(vault, state)?;
    } else {
        harden::enter_sandbox(vault, state)?;
    }
    if check == cli::SandboxCheck::Wait {
        terminal.run_until_exit(signals)?;
        return Ok(());
    }
    let outcome = try_forbidden_for_test(check, parent);
    // Leave the alternate screen first, so the line stays visible.
    drop(terminal);
    print_sandbox_check_for_test(&outcome);
    Ok(())
}

/// Debug builds only: the forbidden action itself. `Ok` means the sandbox
/// allowed it, which the tests treat as a failure; the seccomp checks
/// never return, the process dies by `SIGSYS`. Files are opened with
/// rustix's `openat`, as everywhere in Crystal: std's `File::open` makes
/// musl call the old `open` syscall, which seccomp kills before Landlock
/// could answer.
#[cfg(debug_assertions)]
fn try_forbidden_for_test(
    check: cli::SandboxCheck,
    parent: Option<rustix::process::Pid>,
) -> std::io::Result<()> {
    use cli::SandboxCheck as C;
    use rustix::fs::{CWD, Mode, OFlags, openat};
    use std::os::fd::AsFd;
    use std::os::unix::process::CommandExt;
    let home = std::path::PathBuf::from(harden::env_var(harden::EnvVar::Home).unwrap_or_default());
    let vault = home.join(".crystal/diary");
    let read = OFlags::RDONLY | OFlags::CLOEXEC;
    let create = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
    let owner = Mode::RUSR | Mode::WUSR;
    match check {
        C::ReadOutside => Ok(openat(CWD, home.join(".ssh/id_ed25519"), read, owner).map(drop)?),
        C::WriteOutside => Ok(openat(CWD, home.join("outside"), create, owner).map(drop)?),
        C::OtherVault => {
            let other = home.join(".crystal/other/VERSION");
            Ok(openat(CWD, other, read, owner).map(drop)?)
        }
        C::Socket | C::LandlockTcp => std::net::TcpStream::connect(("127.0.0.1", 9)).map(drop),
        C::LandlockUdp => std::net::UdpSocket::bind(("127.0.0.1", 0)).map(drop),
        C::Socketpair => std::os::unix::net::UnixStream::pair().map(drop),
        C::Thread => std::thread::Builder::new().spawn(|| ()).map(drop),
        C::Memfd => {
            let flags = rustix::fs::MemfdFlags::CLOEXEC;
            Ok(rustix::fs::memfd_create("crystal-check", flags).map(drop)?)
        }
        C::Mkdir | C::LandlockMkdir => Ok(rustix::fs::mkdirat(CWD, vault.join("sub"), owner)?),
        C::Ioctl => {
            #[expect(
                clippy::disallowed_methods,
                reason = "debug-only: an fd of the terminal"
            )]
            let stdin = std::io::stdin();
            Ok(rustix::io::ioctl_fionbio(stdin.as_fd(), false)?)
        }
        C::KillParent | C::LandlockKillParent => {
            let parent = parent.ok_or(std::io::ErrorKind::NotFound)?;
            let signal = rustix::process::Signal::CONT;
            Ok(rustix::process::kill_process(parent, signal)?)
        }
        // exec returns only on failure.
        C::Exec | C::LandlockExec => Err(std::process::Command::new("/usr/bin/true").exec()),
        C::LandlockUnix => std::os::unix::net::UnixStream::connect(home.join("sock")).map(drop),
        // Handled by the caller: it needs the terminal.
        C::Wait => Ok(()),
    }
}

/// Debug builds only: the outcome of a sandbox check, an errno at most.
#[cfg(debug_assertions)]
#[expect(clippy::disallowed_macros, reason = "debug-only test output, an errno")]
fn print_sandbox_check_for_test(outcome: &std::io::Result<()>) {
    match outcome {
        Ok(()) => println!("sandbox-check: ALLOWED"),
        Err(e) => println!(
            "sandbox-check: denied errno={}",
            e.raw_os_error().unwrap_or(0)
        ),
    }
}

/// Debug builds only: the abrupt exits tests/startup.rs checks. Every
/// message is formatted with a fake secret held at runtime, as note text
/// would be, and must never be printed (decision 0096 shows only literal
/// messages).
#[cfg(debug_assertions)]
pub(super) fn crash_for_test(kind: cli::CrashKind) {
    let note = std::hint::black_box(String::from("hunter2"));
    match kind {
        cli::CrashKind::Panic => panic!("forced test panic with note text: {note}"),
        cli::CrashKind::PanicInDrop => {
            struct PanicOnDrop(String);
            impl Drop for PanicOnDrop {
                fn drop(&mut self) {
                    panic!("panic in Drop with note text: {}", self.0);
                }
            }
            let _dropped_while_unwinding = PanicOnDrop(note.clone());
            panic!("forced test panic with note text: {note}");
        }
        cli::CrashKind::StackOverflow => {
            std::hint::black_box(recurse_forever(0));
        }
    }
}

/// black_box keeps the compiler from turning the recursion into a loop.
#[cfg(debug_assertions)]
#[expect(unconditional_recursion, reason = "the point: overflow the stack")]
fn recurse_forever(depth: u64) -> u64 {
    let frame = std::hint::black_box([depth; 64]);
    recurse_forever(frame[0] + 1) + frame[1]
}
