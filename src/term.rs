//! Terminal guard: alternate screen, raw mode, clearing on exit, panic and
//! signals. Note text never reaches the main screen.
//!
//! Parts, one job each:
//! - this file: the controlling terminal (`Tty`), the escape sequences
//!   that enter and leave the screen, and `TerminalGuard`, which holds raw
//!   mode and the alternate screen and restores both on drop, on a panic
//!   (`restore_terminal`) and around a suspend;
//! - `signals`: the self-pipes that turn signals into events, so every
//!   signal that would kill Crystal ends it through the normal exit path;
//! - `wait`: the main loop's wait for keys, signals or a timeout, the idle
//!   clocks for auto-lock, and the window size;
//! - `prompt`: the passphrase prompt, the screen that shows a new
//!   passphrase, and the public-line prompt; every typed byte stays in
//!   fixed, zeroizing buffers.

use std::fmt;
use std::fs::File;
use std::io::{self, Write};
use std::sync::{Mutex, PoisonError, TryLockError};

use rustix::fs::{CWD, Mode, OFlags, openat};
use rustix::io::Errno;
use rustix::process::{Signal, getpid, kill_process};
use rustix::termios::{OptionalActions, Termios, isatty, tcgetattr, tcsetattr};

mod prompt;
mod signals;
mod wait;

pub use prompt::PromptError;
pub use signals::Signals;
pub use wait::{Event, Idle, WAKE_CHECK};

/// Enter the alternate screen, clear it, cursor to top left.
const ENTER_SCREEN: &[u8] = b"\x1b[?1049h\x1b[2J\x1b[H";
/// Turns mouse reports off (SGR, every motion, then button and drag
/// events): only the editor and the viewer turn them on (decisions 0073,
/// 0076), and every way out of the screen and every prompt ends them, so
/// a click never reaches a passphrase or the shell the terminal returns
/// to.
pub const MOUSE_OFF: &[u8] = b"\x1b[?1006l\x1b[?1003l\x1b[?1002l";
/// Turns mouse reports on: button and drag events, as SGR reports. Only
/// the editor's frames write it (`ui::screen`, decision 0073).
pub const MOUSE_ON: &[u8] = b"\x1b[?1002h\x1b[?1006h";
/// Turns mouse reports on with every motion, a button held or not, as SGR
/// reports. Only the viewer's frames write it (`ui::screen`, decision
/// 0076).
pub const MOTION_ON: &[u8] = b"\x1b[?1003h\x1b[?1006h";
/// Turns the terminal's theme reports on (mode 2031): it sends
/// `ESC [ ? 997 ; 1 n` (dark) or `; 2 n` (light) when its theme changes
/// (decision 0079). Written when a session starts; every way out of the
/// screen and every prompt turns them off (`ESC [ ? 2031 l`).
pub const THEME_REPORTS_ON: &[u8] = b"\x1b[?2031h";

/// Close any link a broken-off frame left open (`ui::frame`), mouse
/// reports and theme reports off (`MOUSE_OFF`, `ESC [ ? 2031 l`),
/// turn bracketed paste off and show the
/// cursor again (the shell turns one on and hides the other), clear the
/// alternate screen while still on it, then leave it, so none of its
/// content survives in terminals that keep it around.
const LEAVE_SCREEN: &[u8] =
    b"\x1b]8;;\x1b\\\x1b[?1006l\x1b[?1003l\x1b[?1002l\x1b[?2031l\x1b[?2004l\
\x1b[?25h\x1b[2J\x1b[?1049l";

/// The controlling terminal, opened directly. Redirected stdin or stdout can
/// then neither feed input (a passphrase) nor capture output (the UI).
pub struct Tty {
    file: File,
}

/// Holds only an errno, never any data.
#[derive(Debug)]
pub enum TtyError {
    Open(Errno),
    NotATerminal,
}

impl fmt::Display for TtyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open(errno) => write!(
                f,
                "cannot open /dev/tty ({errno}); Crystal must run in an interactive terminal"
            ),
            Self::NotATerminal => write!(f, "/dev/tty is not a terminal"),
        }
    }
}

impl std::error::Error for TtyError {}

impl Tty {
    /// Startup step 5: require a real terminal and open it directly.
    pub fn open() -> Result<Self, TtyError> {
        // CLOEXEC: no program could inherit the terminal (Crystal starts
        // none; this keeps it so if one ever did).
        // NOCTTY: opening never makes it our controlling terminal.
        let flags = OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NOFOLLOW;
        let fd = openat(CWD, "/dev/tty", flags, Mode::empty()).map_err(TtyError::Open)?;
        if !isatty(&fd) {
            return Err(TtyError::NotATerminal);
        }
        Ok(Self {
            file: File::from(fd),
        })
    }
}

/// What restoring the terminal needs. Set by `TerminalGuard::enter` and
/// taken by the first `restore_terminal` call, from the guard's Drop or from
/// the panic hook, whichever runs first.
struct Saved {
    tty: File,
    original: Termios,
}

static SAVED: Mutex<Option<Saved>> = Mutex::new(None);

/// Raw mode and the alternate screen for as long as it lives. Dropping it,
/// including during a panic unwind, clears and leaves the alternate screen
/// and restores the original terminal settings.
pub struct TerminalGuard {
    tty: File,
}

/// Holds only an errno or an error kind, never any data.
#[derive(Debug)]
pub enum TermError {
    Dup(io::ErrorKind),
    GetAttr(Errno),
    SetAttr(Errno),
    Write(io::ErrorKind),
    Pipe(Errno),
    Signal(io::ErrorKind),
    Poll(Errno),
    Read(io::ErrorKind),
    Stop(Errno),
    WindowSize(Errno),
}

impl fmt::Display for TermError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Dup(kind) => write!(f, "cannot duplicate the terminal fd ({kind})"),
            Self::GetAttr(errno) => write!(f, "cannot read terminal settings ({errno})"),
            Self::SetAttr(errno) => write!(f, "cannot set raw mode ({errno})"),
            Self::Write(kind) => write!(f, "cannot write to the terminal ({kind})"),
            Self::Pipe(errno) => write!(f, "cannot create the signal pipe ({errno})"),
            Self::Signal(kind) => write!(f, "cannot install signal handlers ({kind})"),
            Self::Poll(errno) => write!(f, "cannot wait for input ({errno})"),
            Self::Read(kind) => write!(f, "cannot read from the terminal ({kind})"),
            Self::Stop(errno) => write!(f, "cannot suspend ({errno})"),
            Self::WindowSize(errno) => write!(f, "cannot read the terminal size ({errno})"),
        }
    }
}

impl std::error::Error for TermError {}

impl TerminalGuard {
    /// Raw mode: no echo, no line buffering, no signals from keys; each key
    /// arrives as pressed. Then the alternate screen.
    pub fn enter(tty: Tty) -> Result<Self, TermError> {
        // The guard exists before anything changes, so its Drop restores
        // the terminal whichever step of engage() fails.
        let mut guard = Self { tty: tty.file };
        guard.engage()?;
        Ok(guard)
    }

    /// Saves the current settings, enters raw mode, then the alternate
    /// screen. Also used on resume after a suspend: the shell may have
    /// changed the settings meanwhile, so they are read again.
    fn engage(&mut self) -> Result<(), TermError> {
        // Duplicate before raw mode, so a failure here leaves the terminal
        // untouched.
        let restore_tty = self.tty.try_clone().map_err(|e| TermError::Dup(e.kind()))?;
        let original = tcgetattr(&self.tty).map_err(TermError::GetAttr)?;
        let mut raw = original.clone();
        raw.make_raw();
        tcsetattr(&self.tty, OptionalActions::Now, &raw).map_err(TermError::SetAttr)?;
        // Single-threaded: nothing else can hold the lock here.
        *SAVED.lock().unwrap_or_else(PoisonError::into_inner) = Some(Saved {
            tty: restore_tty,
            original,
        });
        self.tty
            .write_all(ENTER_SCREEN)
            .map_err(|e| TermError::Write(e.kind()))
    }

    /// After `Event::Suspend`: restore the terminal, stop, and re-engage
    /// once resumed. Ctrl+Z is a key, not a suspend
    /// (decision 0045). An unlocked session locks
    /// before calling this, so a stopped Crystal holds no notes
    /// (decision 0048).
    pub fn suspend(&mut self) -> Result<(), TermError> {
        restore_terminal();
        // SIGSTOP cannot be caught. kill() on ourselves returns only after
        // a SIGCONT (fg or bg) has resumed the process.
        kill_process(getpid(), Signal::STOP).map_err(TermError::Stop)?;
        self.engage()
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

/// Clears and leaves the alternate screen and restores the saved settings,
/// at most once. Called by the panic hook before it prints, so the message
/// lands on the normal screen. Never blocks and never panics: try_lock, so
/// a panic that starts inside this function skips instead of deadlocking.
/// A poisoned lock is still used; restoring the terminal matters more.
pub fn restore_terminal() {
    let saved = match SAVED.try_lock() {
        Ok(mut saved) => saved.take(),
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner().take(),
        Err(TryLockError::WouldBlock) => return,
    };
    let Some(mut saved) = saved else {
        return;
    };
    // Errors are ignored: there is nothing better to do. Flush (TCSAFLUSH)
    // also discards unread input, so keys typed into Crystal never reach
    // the shell after exit.
    let _ = saved.tty.write_all(LEAVE_SCREEN);
    let _ = tcsetattr(&saved.tty, OptionalActions::Flush, &saved.original);
}
