//! Terminal guard: alternate screen, raw mode, clearing on exit, panic and
//! signals. Note text never reaches the main screen.

use std::fmt;
use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use std::ops::RangeInclusive;
use std::os::fd::OwnedFd;
use std::sync::{Mutex, PoisonError, TryLockError};

use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::{CWD, Mode, OFlags, openat};
use rustix::io::Errno;
use rustix::pipe::{PipeFlags, pipe_with};
use rustix::process::{Signal, getpid, kill_process};
use rustix::termios::{
    OptionalActions, QueueSelector, Termios, isatty, tcflush, tcgetattr, tcgetwinsize, tcsetattr,
};
use zeroize::{Zeroize, Zeroizing};

use crate::crypto::Passphrase;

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
        // CLOEXEC: the age plugin must not inherit the terminal.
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

/// Every catchable signal whose default action kills Crystal without
/// running Drop: the terminal would stay raw on the alternate screen, and
/// later notes would not be zeroized. Each one ends Crystal through the
/// normal exit path instead. Not listed, so left at their defaults:
/// - SIGKILL, SIGSTOP: cannot be caught.
/// - SIGILL, SIGFPE, SIGSEGV, SIGBUS, SIGTRAP, SIGSYS, SIGABRT: raised by a
///   fault or by abort(); returning from a handler would rerun the fault.
/// - SIGTTIN, SIGTTOU: the kernel raises them again each time it restarts
///   the terminal call that caused them, so a handler would loop.
/// - SIGPIPE: the Rust runtime ignores it; writes return EPIPE instead.
const EXIT_SIGNALS: [Signal; 14] = [
    Signal::TERM,
    Signal::HUP,
    Signal::INT,
    Signal::QUIT,
    Signal::USR1,
    Signal::USR2,
    Signal::ALARM,
    Signal::VTALARM,
    Signal::PROF,
    Signal::XCPU,
    Signal::XFSZ,
    Signal::IO,
    Signal::POWER,
    Signal::STKFLT,
];

/// Linux real-time signals on x86_64, 32 to 64 (the kernel's SIGRTMIN and
/// _NSIG). Their default action also kills the process.
const RT_SIGNALS: RangeInclusive<i32> = 32..=64;

/// The C library keeps the lowest real-time signals for itself and refuses
/// handlers for them with EINVAL (musl: 32 to 34; glibc: 32 and 33). Those
/// stay uncatchable, like SIGKILL; any other failure is an error.
const LIBC_RESERVED_MAX: i32 = 34;

/// Self-pipes for signals: one for exit, one for suspend (SIGTSTP), one
/// for resize (SIGWINCH). Each handler only writes one byte to its pipe
/// (async-signal-safe); the main loop sees it. No thread, no socketpair
/// (both denied by the sandbox).
pub struct Signals {
    exit: OwnedFd,
    suspend: OwnedFd,
    resize: OwnedFd,
}

impl Signals {
    /// Register before entering the terminal guard, so no signal can kill
    /// or stop the process while the terminal is raw.
    pub fn register() -> Result<Self, TermError> {
        let signal_failed = |e: io::Error| TermError::Signal(e.kind());

        let (exit, exit_write) = self_pipe()?;
        for signal in EXIT_SIGNALS {
            on_signal(signal.as_raw(), &exit_write).map_err(signal_failed)?;
        }
        for signal in RT_SIGNALS {
            match on_signal(signal, &exit_write) {
                Ok(()) => {}
                Err(e) if signal <= LIBC_RESERVED_MAX && e.kind() == ErrorKind::InvalidInput => {}
                Err(e) => return Err(signal_failed(e)),
            }
        }

        let (suspend, suspend_write) = self_pipe()?;
        on_signal(Signal::TSTP.as_raw(), &suspend_write).map_err(signal_failed)?;

        // SIGWINCH is ignored by default; the handler only wakes the loop.
        let (resize, resize_write) = self_pipe()?;
        on_signal(Signal::WINCH.as_raw(), &resize_write).map_err(signal_failed)?;

        Ok(Self {
            exit,
            suspend,
            resize,
        })
    }
}

/// Empties a signal pipe, so a burst of one signal is handled once. The
/// read end is non-blocking, so this stops at "would block".
impl Signals {
    /// Drops a SIGTSTP that came while nothing watched for it: the
    /// passphrase prompts and questions do not, since there is nothing to
    /// lock there (and at the `restore` question, stopping would keep the
    /// just-decrypted vault in a stopped process). Called when a session
    /// starts, so it does not lock at once.
    pub fn forget_suspend(&self) {
        drain(&self.suspend);
    }
}

fn drain(pipe: &OwnedFd) {
    let mut byte = [0u8; 16];
    while matches!(rustix::io::read(pipe, &mut byte), Ok(n) if n > 0) {}
}

/// A non-blocking pipe: (read end, write end). The write end is only
/// cloned for handlers and then dropped.
fn self_pipe() -> Result<(OwnedFd, OwnedFd), TermError> {
    pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK).map_err(TermError::Pipe)
}

/// From now on, `signal` writes one byte to `pipe`. signal-hook owns the
/// fd it is given, so each signal gets its own copy of the write end.
fn on_signal(signal: i32, pipe: &OwnedFd) -> io::Result<()> {
    signal_hook::low_level::pipe::register(signal, pipe.try_clone()?).map(drop)
}

/// What woke the viewer loop.
#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    /// This many key bytes were read into the caller's buffer.
    Keys(usize),
    /// The window changed size: read the size again and redraw everything.
    Redraw,
    /// SIGTSTP from outside: the caller locks, then calls `suspend`, which
    /// stops the process until SIGCONT (decision 0048).
    Suspend,
    /// An exit signal, or the terminal was closed (hangup).
    Exit,
    /// The timeout passed with nothing else happening.
    Timeout,
}

/// The longest single wait for input. The wait's timeout runs on the
/// monotonic clock, which stops while the computer sleeps; after a wake,
/// a time limit is checked again at most this late (decision 0050).
pub const WAKE_CHECK: std::time::Duration = std::time::Duration::from_secs(5);

/// Time since the last key or paste, on two clocks (decision 0050), for
/// auto-lock.
pub struct Idle {
    monotonic: std::time::Instant,
    wall: std::time::SystemTime,
}

impl Idle {
    /// Starts counting now.
    pub fn start() -> Self {
        Self {
            monotonic: std::time::Instant::now(),
            wall: std::time::SystemTime::now(),
        }
    }

    /// How long since `start`.
    pub fn elapsed(&self) -> std::time::Duration {
        idle_time(self.monotonic.elapsed(), self.wall.elapsed().ok())
    }
}

/// The idle time: the longer of the two clocks. The monotonic clock stops
/// while the computer sleeps; the wall clock does not, so sleep counts.
/// The wall clock can be set back (`None` once it is behind the last
/// input), but the monotonic clock still counts then, so changing the
/// time cannot delay a lock; setting it forward only locks sooner.
fn idle_time(
    monotonic: std::time::Duration,
    wall: Option<std::time::Duration>,
) -> std::time::Duration {
    wall.map_or(monotonic, |wall| wall.max(monotonic))
}

/// A wait's timeout for `poll`.
fn timespec(t: std::time::Duration) -> rustix::event::Timespec {
    rustix::event::Timespec {
        tv_sec: i64::try_from(t.as_secs()).unwrap_or(i64::MAX),
        tv_nsec: i64::from(t.subsec_nanos()),
    }
}

/// Used when the terminal reports a size of zero (some serial consoles
/// and fresh ptys), so layout never divides an empty area.
const FALLBACK_SIZE: (u16, u16) = (80, 24);

impl TerminalGuard {
    /// Waits for keys, a resize, a suspend or an exit signal. Exit wins
    /// over suspend, suspend over resize, resize over keys. Suspend
    /// (SIGTSTP; raw mode makes Ctrl+Z an ordinary key, the editor's undo)
    /// is only reported: the caller locks, then calls `suspend`.
    ///
    /// `timeout` bounds the wait (`None`: wait for an event); auto-lock
    /// uses it.
    pub fn wait(
        &mut self,
        signals: &Signals,
        keys: &mut [u8],
        timeout: Option<std::time::Duration>,
    ) -> Result<Event, TermError> {
        let timeout = timeout.map(timespec);
        loop {
            let mut fds = [
                PollFd::new(&self.tty, PollFlags::IN),
                PollFd::new(&signals.exit, PollFlags::IN),
                PollFd::new(&signals.suspend, PollFlags::IN),
                PollFd::new(&signals.resize, PollFlags::IN),
            ];
            match poll(&mut fds, timeout.as_ref()) {
                Ok(0) => return Ok(Event::Timeout),
                Ok(_) => {}
                Err(Errno::INTR) => continue,
                Err(errno) => return Err(TermError::Poll(errno)),
            }
            let [key, exit, suspend, resize] = fds.map(|fd| !fd.revents().is_empty());
            if exit {
                return Ok(Event::Exit);
            }
            if suspend {
                drain(&signals.suspend);
                return Ok(Event::Suspend);
            }
            if resize {
                drain(&signals.resize);
                return Ok(Event::Redraw);
            }
            if !key {
                continue;
            }
            let n = match self.tty.read(keys) {
                // Hangup: the terminal reads as end of file or EIO.
                Ok(0) => return Ok(Event::Exit),
                Ok(n) => n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) if e.raw_os_error() == Some(Errno::IO.raw_os_error()) => {
                    return Ok(Event::Exit);
                }
                Err(e) => return Err(TermError::Read(e.kind())),
            };
            return Ok(Event::Keys(n));
        }
    }

    /// The window size as (columns, rows), or 80 by 24 if the terminal
    /// reports zero for either.
    pub fn size(&self) -> Result<(u16, u16), TermError> {
        let size = tcgetwinsize(&self.tty).map_err(TermError::WindowSize)?;
        if size.ws_col == 0 || size.ws_row == 0 {
            return Ok(FALLBACK_SIZE);
        }
        Ok((size.ws_col, size.ws_row))
    }

    /// The terminal, for the frame writer (`ui::screen`) only.
    pub(crate) fn output(&mut self) -> &mut File {
        &mut self.tty
    }

    /// Debug builds only (`--skip-unlock-for-test`): a key or an exit
    /// signal returns; suspend and resize keep waiting. Keys are read and
    /// discarded, never stored or shown.
    #[cfg(debug_assertions)]
    pub fn run_until_exit(&mut self, signals: &Signals) -> Result<(), TermError> {
        let mut keys = Zeroizing::new([0u8; 64]);
        loop {
            match self.wait(signals, &mut keys[..], None)? {
                // Nothing is unlocked here: stop at once.
                Event::Suspend => self.suspend()?,
                Event::Redraw | Event::Timeout => {}
                Event::Keys(_) | Event::Exit => return Ok(()),
            }
        }
    }
}

/// The longest passphrase accepted, in bytes. The buffer is allocated at
/// this size up front and a longer input is refused, so it never grows
/// (growing would copy the passphrase and free the old buffer unwiped).
pub const MAX_PASSPHRASE: usize = 1024;

/// Before a prompt: any link a broken-off frame left open closed
/// (`ui::frame`), mouse reports off (`MOUSE_OFF`), bracketed paste off
/// and the cursor shown, then clear
/// the alternate screen, cursor to top left. The shell's frames turn
/// paste on and hide the cursor (`ui::screen`); at a prompt after a lock,
/// a paste would arrive wrapped in `ESC [ 200 ~`, and ESC cancels
/// (decision 0048). The shell's next full redraw turns both back.
const CLEAR_SCREEN: &[u8] =
    b"\x1b]8;;\x1b\\\x1b[?1006l\x1b[?1003l\x1b[?1002l\x1b[?2031l\x1b[?2004l\
\x1b[?25h\x1b[2J\x1b[H";

const CTRL_C: u8 = 0x03;
const BACKSPACE: u8 = 0x08;
const CTRL_U: u8 = 0x15;
const ESC: u8 = 0x1b;
const DELETE: u8 = 0x7f;

/// Why a passphrase prompt ended without a passphrase. Fixed text and
/// errnos only, never any typed byte.
#[derive(Debug, PartialEq, Eq)]
pub enum PromptError {
    /// Ctrl+C, Esc, or an exit signal.
    Cancelled,
    /// More than `MAX_PASSPHRASE` bytes.
    TooLong,
    /// Not valid UTF-8 (age tools take a text passphrase, and a Crystal
    /// passphrase file must open with them too).
    NotText,
    /// `show_new_passphrase` was given something other than a generated
    /// code; nothing was shown.
    NotACode,
    /// The terminal went away (hangup or end of input).
    Closed,
    /// No key within the prompt's limit (the `restore` question), or the
    /// new passphrase on screen for its limit.
    TimedOut,
    Flush(Errno),
    Poll(Errno),
    Read(ErrorKind),
    Write(ErrorKind),
}

impl fmt::Display for PromptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => write!(f, "passphrase entry cancelled"),
            Self::TooLong => write!(f, "passphrase longer than {MAX_PASSPHRASE} bytes"),
            Self::NotText => write!(f, "passphrase is not valid UTF-8 text"),
            Self::NotACode => write!(f, "the new passphrase cannot be shown"),
            Self::Closed => write!(f, "the terminal closed during passphrase entry"),
            Self::TimedOut => write!(
                f,
                "no answer in time: Crystal quit, wiping the vault from memory; nothing was \
                 changed"
            ),
            Self::Flush(errno) => write!(f, "cannot discard earlier input ({errno})"),
            Self::Poll(errno) => write!(f, "cannot wait for input ({errno})"),
            Self::Read(kind) => write!(f, "cannot read the terminal ({kind})"),
            Self::Write(kind) => write!(f, "cannot write to the terminal ({kind})"),
        }
    }
}

impl std::error::Error for PromptError {}

/// What one input byte did to the line.
#[derive(Debug, PartialEq, Eq)]
enum Feed {
    More,
    Enter,
    Cancel,
    TooLong,
}

/// Escape sequences at a prompt (decision 0074). Arrow and function keys,
/// and the arrows the terminal sends for the mouse wheel, arrive as
/// `ESC [ ... final` or `ESC O final` (ECMA-48): skipped whole, so none of
/// their bytes is typed. ESC followed by anything else (Alt and a key)
/// cancels, and so does a lone ESC at the end of a read that did not fill
/// the buffer: the Esc key. Keeps no bytes, only where it is.
#[derive(Default)]
struct Escapes(Escape);

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Escape {
    #[default]
    None,
    Esc,
    Csi,
    Ss3,
}

/// What `Escapes` makes of a byte.
enum Step {
    Key,
    Skip,
    Cancel,
}

impl Escapes {
    fn step(&mut self, byte: u8) -> Step {
        let (next, step) = match (self.0, byte) {
            (Escape::None, ESC) => (Escape::Esc, Step::Skip),
            (Escape::None, _) => (Escape::None, Step::Key),
            (Escape::Esc, b'[') => (Escape::Csi, Step::Skip),
            (Escape::Esc, b'O') => (Escape::Ss3, Step::Skip),
            // Parameter and intermediate bytes, then a final byte.
            (Escape::Csi, 0x20..=0x3f) => (Escape::Csi, Step::Skip),
            (Escape::Csi | Escape::Ss3, 0x40..=0x7e) => (Escape::None, Step::Skip),
            // Alt and a key, or a broken sequence.
            (Escape::Esc | Escape::Csi | Escape::Ss3, _) => (Escape::None, Step::Cancel),
        };
        self.0 = next;
        step
    }
}

/// One read through `escapes` into `feed`, up to the byte that ends the
/// line; `full` when the read filled its buffer, so a lone ESC at its end
/// may start a sequence that the next read finishes.
fn feed_read(
    escapes: &mut Escapes,
    bytes: &[u8],
    full: bool,
    mut feed: impl FnMut(u8) -> Feed,
) -> Feed {
    for &byte in bytes {
        match escapes.step(byte) {
            Step::Skip => {}
            Step::Cancel => return Feed::Cancel,
            Step::Key => match feed(byte) {
                Feed::More => {}
                done => return done,
            },
        }
    }
    if escapes.0 == Escape::Esc && !full {
        Feed::Cancel
    } else {
        Feed::More
    }
}

/// At the new passphrase's screen: Enter goes on, Ctrl+C or Esc cancels,
/// every other key is ignored.
fn enter_or_cancel(byte: u8) -> Feed {
    match byte {
        b'\r' | b'\n' => Feed::Enter,
        CTRL_C | ESC => Feed::Cancel,
        _ => Feed::More,
    }
}

/// The typed passphrase, in a buffer of fixed capacity that is wiped on
/// drop. Deleted bytes are zeroed at once, not just cut off, so the spare
/// capacity never holds old input either.
struct LineEditor(Zeroizing<Vec<u8>>);

impl LineEditor {
    fn new() -> Self {
        Self(Zeroizing::new(Vec::with_capacity(MAX_PASSPHRASE)))
    }

    fn feed(&mut self, byte: u8) -> Feed {
        match byte {
            // Raw mode turns off CR-to-NL, so Enter arrives as CR. An
            // empty line is ignored rather than refused.
            b'\r' | b'\n' if self.0.is_empty() => Feed::More,
            b'\r' | b'\n' => Feed::Enter,
            // One whole UTF-8 character: continuation bytes (10xxxxxx),
            // then the byte that starts it.
            DELETE | BACKSPACE => {
                let mut len = self.0.len();
                while len > 0 {
                    len -= 1;
                    if self.0[len] & 0xc0 != 0x80 {
                        break;
                    }
                }
                self.truncate(len);
                Feed::More
            }
            CTRL_U => {
                self.truncate(0);
                Feed::More
            }
            // ESC is handled by `Escapes` first (decision 0074); here it
            // only ever cancels.
            CTRL_C | ESC => Feed::Cancel,
            // Other control bytes (Tab, Ctrl+Z, ...) are ignored.
            0..0x20 => Feed::More,
            _ if self.0.len() == MAX_PASSPHRASE => Feed::TooLong,
            _ => {
                self.0.push(byte);
                Feed::More
            }
        }
    }

    fn truncate(&mut self, len: usize) {
        self.0[len..].zeroize();
        self.0.truncate(len);
    }

    /// The buffer itself becomes the passphrase: no copy is made.
    fn finish(self) -> Result<Passphrase, PromptError> {
        Passphrase::new(self.0).ok_or(PromptError::NotText)
    }
}

impl TerminalGuard {
    /// Asks for a passphrase on the alternate screen. Nothing is echoed,
    /// not even asterisks, which would show the length. Enter accepts,
    /// Backspace deletes a character, Ctrl+U clears, Ctrl+C or Esc (or an
    /// exit signal) cancels. Keys typed before the prompt appeared are
    /// discarded: the terminal echoed them while it was not yet raw.
    pub fn read_passphrase(
        &mut self,
        signals: &Signals,
        prompt: &str,
    ) -> Result<Passphrase, PromptError> {
        self.discard_input()?;
        self.show(prompt.as_bytes())?;
        let result = self
            .read_line_raw(signals, LineEditor::new())
            .and_then(LineEditor::finish);
        self.show(b"")?;
        result
    }

    /// For `crystal init` and `passwd` (decision 0083): shows the new
    /// passphrase, a generated code, between `before` and `after` on the
    /// alternate screen (never in the scrollback) and waits. Enter returns;
    /// Ctrl+C, Esc or an exit signal cancels; other keys and a resize
    /// change nothing. After `limit` on screen, `TimedOut`, so the code
    /// does not stay on an unattended screen. The screen is cleared every
    /// way out. Only a code in its shown form is written: anything else
    /// is `NotACode`, before the screen changes.
    pub fn show_new_passphrase(
        &mut self,
        signals: &Signals,
        before: &str,
        code: &Passphrase,
        after: &str,
        limit: std::time::Duration,
    ) -> Result<(), PromptError> {
        let shown = code.shown_code().ok_or(PromptError::NotACode)?;
        self.discard_input()?;
        self.show(before.as_bytes())?;
        self.tty
            .write_all(shown)
            .and_then(|()| self.tty.write_all(after.as_bytes()))
            .map_err(|e| PromptError::Write(e.kind()))?;
        let mut chunk = Zeroizing::new([0u8; 64]);
        let mut escapes = Escapes::default();
        let shown_at = Idle::start();
        let result = loop {
            let n = match self.next_keys(signals, &mut chunk[..], Some((&shown_at, limit))) {
                Ok(Some(n)) => n,
                Ok(None) => continue,
                Err(e) => break Err(e),
            };
            let full = n == chunk.len();
            match feed_read(&mut escapes, &chunk[..n], full, enter_or_cancel) {
                Feed::Enter => break Ok(()),
                Feed::Cancel => break Err(PromptError::Cancelled),
                Feed::More | Feed::TooLong => {}
            }
        };
        self.show(b"")?;
        result
    }

    /// Before a prompt: mouse reports off, then the input waiting is
    /// discarded, reports sent before that included (decision 0073). The
    /// prompt is shown after this, so nothing typed once it is on screen is
    /// lost; a report that still slips through can only cancel the prompt,
    /// as its ESC does, never add to a passphrase.
    fn discard_input(&mut self) -> Result<(), PromptError> {
        self.tty
            .write_all(MOUSE_OFF)
            .map_err(|e| PromptError::Write(e.kind()))?;
        tcflush(&self.tty, QueueSelector::IFlush).map_err(PromptError::Flush)
    }

    /// Clears the alternate screen (paste mode off, cursor shown) and
    /// writes `text` at the top left.
    fn show(&mut self, text: &[u8]) -> Result<(), PromptError> {
        let write = |tty: &mut File, bytes| tty.write_all(bytes);
        write(&mut self.tty, CLEAR_SCREEN)
            .and_then(|()| write(&mut self.tty, text))
            .map_err(|e| PromptError::Write(e.kind()))
    }

    /// Waits for keys, a resize or an exit signal and reads up to
    /// `chunk.len()` keys into `chunk`. `None` is a resize. An exit signal
    /// cancels; a closed terminal is `Closed`. With a `limit`, once the
    /// time since the last key reaches it, `TimedOut`; each wait lasts at
    /// most `WAKE_CHECK`, so sleep counts (decision 0050).
    fn next_keys(
        &mut self,
        signals: &Signals,
        chunk: &mut [u8],
        limit: Option<(&Idle, std::time::Duration)>,
    ) -> Result<Option<usize>, PromptError> {
        loop {
            let timeout = match limit {
                None => None,
                Some((idle, limit)) => {
                    let left = limit.saturating_sub(idle.elapsed());
                    if left.is_zero() {
                        return Err(PromptError::TimedOut);
                    }
                    Some(timespec(left.min(WAKE_CHECK)))
                }
            };
            let mut fds = [
                PollFd::new(&self.tty, PollFlags::IN),
                PollFd::new(&signals.exit, PollFlags::IN),
                PollFd::new(&signals.resize, PollFlags::IN),
            ];
            match poll(&mut fds, timeout.as_ref()) {
                // The wait ran out: check the limit again.
                Ok(0) => continue,
                Ok(_) => {}
                Err(Errno::INTR) => continue,
                Err(errno) => return Err(PromptError::Poll(errno)),
            }
            let [key, exit, resize] = fds.map(|fd| !fd.revents().is_empty());
            if exit {
                return Err(PromptError::Cancelled);
            }
            if resize {
                drain(&signals.resize);
                return Ok(None);
            }
            if !key {
                continue;
            }
            return match self.tty.read(chunk) {
                Ok(0) => Err(PromptError::Closed),
                Ok(n) => Ok(Some(n)),
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                // A hung-up terminal reads as EIO.
                Err(e) if e.raw_os_error() == Some(Errno::IO.raw_os_error()) => {
                    Err(PromptError::Closed)
                }
                Err(e) => Err(PromptError::Read(e.kind())),
            };
        }
    }

    /// The keys up to Enter into `line`, not yet checked. Each read lands
    /// in a small stack buffer that is wiped on drop; bytes after Enter in
    /// the same read are discarded with it. A resize leaves the prompt as
    /// it is, at the top left, and keeps the keys typed so far.
    fn read_line_raw(
        &mut self,
        signals: &Signals,
        mut line: LineEditor,
    ) -> Result<LineEditor, PromptError> {
        let mut chunk = Zeroizing::new([0u8; 64]);
        let mut escapes = Escapes::default();
        loop {
            let Some(n) = self.next_keys(signals, &mut chunk[..], None)? else {
                continue;
            };
            let full = n == chunk.len();
            match feed_read(&mut escapes, &chunk[..n], full, |b| line.feed(b)) {
                Feed::More => {}
                Feed::Enter => return Ok(line),
                Feed::Cancel => return Err(PromptError::Cancelled),
                Feed::TooLong => return Err(PromptError::TooLong),
            }
        }
    }

    /// Asks for one line of public text, such as an age recipient, and
    /// echoes it: printable ASCII without spaces only, at most
    /// `MAX_PUBLIC_LINE` characters, so nothing typed can be a terminal
    /// control sequence. Enter returns the line (possibly empty);
    /// Backspace and Ctrl+U edit; Ctrl+C, Esc or an exit signal cancels.
    /// Its buffers are wiped and the line is returned in a `Zeroizing`,
    /// though it reads only public answers (the `restore` word, a vault
    /// name).
    ///
    /// `limit`: with no key for this long, `TimedOut`. The `restore`
    /// question passes `AUTO_LOCK`, since the decrypted vault waits
    /// behind it (decision 0048); a resize does not count as a key.
    pub fn read_public_line(
        &mut self,
        signals: &Signals,
        prompt: &str,
        limit: Option<std::time::Duration>,
    ) -> Result<Zeroizing<String>, PromptError> {
        self.discard_input()?;
        self.show(prompt.as_bytes())?;
        let mut line = PublicLine::default();
        let mut chunk = Zeroizing::new([0u8; PUBLIC_CHUNK]);
        let mut echo = Zeroizing::new(Vec::with_capacity(ECHO_CAPACITY));
        let mut last_key = Idle::start();
        let mut escapes = Escapes::default();
        let result = loop {
            // A resize leaves the public line as it is: what was typed is
            // on the screen and stays there.
            let waiting = limit.map(|limit| (&last_key, limit));
            let Some(n) = self.next_keys(signals, &mut chunk[..], waiting)? else {
                continue;
            };
            last_key = Idle::start();
            let full = n == chunk.len();
            let fed = feed_read(&mut escapes, &chunk[..n], full, |b| line.feed(b, &mut echo));
            let done = match fed {
                Feed::More => None,
                Feed::Enter => Some(Ok(line.0.clone())),
                Feed::Cancel => Some(Err(PromptError::Cancelled)),
                Feed::TooLong => Some(Err(PromptError::TooLong)),
            };
            self.tty
                .write_all(&echo)
                .map_err(|e| PromptError::Write(e.kind()))?;
            echo.clear();
            if let Some(done) = done {
                break done;
            }
        };
        self.show(b"")?;
        result
    }
}

/// The longest public line `read_public_line` accepts. An age X25519
/// recipient is 62 characters; plugin recipients (Phase 8) are longer.
pub const MAX_PUBLIC_LINE: usize = 256;

/// Keys read at once by `read_public_line`.
const PUBLIC_CHUNK: usize = 64;

/// The most `PublicLine::feed` can echo for one chunk: 3 bytes for each
/// character erased (at most the line plus the chunk) and one byte for
/// each character typed. Sized once, the echo buffer never reallocates,
/// so no unwiped copy of a typed line is left behind.
const ECHO_CAPACITY: usize = 3 * (MAX_PUBLIC_LINE + PUBLIC_CHUNK) + PUBLIC_CHUNK;

/// The line being typed at a public prompt, and what to echo for each key.
/// Its capacity is fixed at `MAX_PUBLIC_LINE`, so it never reallocates,
/// and it is wiped on drop.
struct PublicLine(Zeroizing<String>);

impl Default for PublicLine {
    fn default() -> Self {
        Self(Zeroizing::new(String::with_capacity(MAX_PUBLIC_LINE)))
    }
}

impl PublicLine {
    fn feed(&mut self, byte: u8, echo: &mut Vec<u8>) -> Feed {
        match byte {
            b'\r' | b'\n' => Feed::Enter,
            DELETE | BACKSPACE => {
                if self.0.pop().is_some() {
                    echo.extend_from_slice(b"\x08 \x08");
                }
                Feed::More
            }
            CTRL_U => {
                for _ in 0..self.0.len() {
                    echo.extend_from_slice(b"\x08 \x08");
                }
                self.0.clear();
                Feed::More
            }
            CTRL_C | ESC => Feed::Cancel,
            0x21..=0x7e if self.0.len() == MAX_PUBLIC_LINE => Feed::TooLong,
            0x21..=0x7e => {
                self.0.push(char::from(byte));
                echo.push(byte);
                Feed::More
            }
            // Spaces, other control bytes and non-ASCII are ignored.
            _ => Feed::More,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decision 0050: sleep counts (the wall clock ran on), and a clock set
    /// back cannot delay a lock (the monotonic clock still counts).
    /// Every way out of the screen (`LEAVE_SCREEN`, also after a panic
    /// or signal) and every prompt (`CLEAR_SCREEN`) turns mouse reports
    /// (decision 0073) and theme reports (decision 0079) off.
    #[test]
    fn leaving_and_prompts_turn_mouse_reports_off() {
        for bytes in [LEAVE_SCREEN, CLEAR_SCREEN] {
            assert!(bytes.windows(MOUSE_OFF.len()).any(|w| w == MOUSE_OFF));
            let off = b"\x1b[?2031l";
            assert!(bytes.windows(off.len()).any(|w| w == off));
        }
        // Every kind Crystal turns on: buttons (0073), every motion (0076)
        // and SGR.
        for mode in [&b"\x1b[?1002l"[..], b"\x1b[?1003l", b"\x1b[?1006l"] {
            assert!(MOUSE_OFF.windows(mode.len()).any(|w| w == mode));
        }
    }

    #[test]
    fn idle_time_is_the_longer_clock() {
        let min = |m: u64| std::time::Duration::from_secs(m * 60);
        // Slept 10 hours after 1 minute idle: locked at once on wake.
        assert_eq!(idle_time(min(1), Some(min(600))), min(600));
        // The clock was set back behind the last key.
        assert_eq!(idle_time(min(4), None), min(4));
        // The clock was set back, but not behind the last key.
        assert_eq!(idle_time(min(4), Some(min(1))), min(4));
        assert!(idle_time(min(1), Some(min(600))) >= crate::app::AUTO_LOCK);
    }

    fn public(keys: &[u8]) -> (String, Vec<u8>, Vec<Feed>) {
        let mut line = PublicLine::default();
        let mut echo = Vec::new();
        let feeds = keys.iter().map(|b| line.feed(*b, &mut echo)).collect();
        (line.0.to_string(), echo, feeds)
    }

    #[test]
    fn public_line_editing_and_echo() {
        let (text, echo, _) = public(b"age1xyz");
        assert_eq!(
            (text.as_str(), echo.as_slice()),
            ("age1xyz", &b"age1xyz"[..])
        );
        let (text, echo, _) = public(b"ab\x7fc");
        assert_eq!(text, "ac");
        assert_eq!(echo, b"ab\x08 \x08c");
        let (text, _, _) = public(b"junk\x15age1");
        assert_eq!(text, "age1");
        // Spaces, controls and non-ASCII are neither kept nor echoed: an
        // escape sequence can never be written back to the terminal.
        let (text, echo, _) = public("a b\tc\x07ü".as_bytes());
        assert_eq!((text.as_str(), echo.as_slice()), ("abc", &b"abc"[..]));
        assert_eq!(public(b"x\r").2[1], Feed::Enter);
        assert_eq!(public(b"\r").2[0], Feed::Enter, "an empty line is returned");
        assert_eq!(public(b"x\x03").2[1], Feed::Cancel);
        assert_eq!(public(b"x\x1b").2[1], Feed::Cancel);
        let long = vec![b'a'; MAX_PUBLIC_LINE + 1];
        assert_eq!(public(&long).2[MAX_PUBLIC_LINE], Feed::TooLong);
    }

    // A pasted secret must leave no unwiped copy: neither buffer may
    // reallocate, even for the most echo one chunk can cause (a full
    // line erased, then type-and-erase for the rest of the chunk).
    #[test]
    fn public_line_buffers_never_reallocate() {
        let mut line = PublicLine::default();
        let mut echo = Zeroizing::new(Vec::with_capacity(ECHO_CAPACITY));
        for _ in 0..MAX_PUBLIC_LINE {
            line.feed(b'a', &mut echo);
        }
        echo.clear();
        let (line_capacity, echo_capacity) = (line.0.capacity(), echo.capacity());
        let mut chunk = vec![CTRL_U];
        while chunk.len() + 2 <= PUBLIC_CHUNK {
            chunk.extend_from_slice(&[b'a', CTRL_U]);
        }
        for byte in chunk {
            line.feed(byte, &mut echo);
        }
        assert_eq!(line.0.capacity(), line_capacity);
        assert_eq!(echo.capacity(), echo_capacity);
        assert!(echo.len() <= ECHO_CAPACITY, "{}", echo.len());
    }

    /// Reads through `Escapes` into a passphrase line, as `read_line_raw`
    /// does: each slice one read, the last one not full.
    fn prompt(reads: &[&[u8]]) -> (Feed, Vec<u8>) {
        let mut line = LineEditor::new();
        let mut escapes = Escapes::default();
        for (i, read) in reads.iter().enumerate() {
            let full = i + 1 < reads.len();
            match feed_read(&mut escapes, read, full, |b| line.feed(b)) {
                Feed::More => {}
                done => return (done, line.0.to_vec()),
            }
        }
        (Feed::More, line.0.to_vec())
    }

    /// Arrows, the wheel's arrows, function keys and mouse reports are
    /// skipped whole at a prompt: none of their bytes is typed, and none
    /// cancels (decision 0074).
    #[test]
    fn escape_sequences_are_skipped_at_prompts() {
        let keys = b"ab\x1b[A\x1b[B\x1bOAc\x1b[1;5C\x1b[15~\x1b[<64;5;5Md\r";
        assert_eq!(prompt(&[keys]), (Feed::Enter, b"abcd".to_vec()));
        // Split anywhere by a full read: the same.
        for at in 1..keys.len() {
            assert_eq!(
                prompt(&[&keys[..at], &keys[at..]]),
                (Feed::Enter, b"abcd".to_vec())
            );
        }
        // The public line echoes nothing for them either.
        let mut line = PublicLine::default();
        let mut echo = Vec::new();
        let fed = feed_read(&mut Escapes::default(), b"x\x1b[Ay\r", false, |b| {
            line.feed(b, &mut echo)
        });
        assert_eq!(
            (fed, line.0.as_str(), echo.as_slice()),
            (Feed::Enter, "xy", &b"xy"[..])
        );
    }

    /// Esc alone cancels, at the end of a read that did not fill the
    /// buffer; at the end of a full one it waits. Alt and a key, Esc
    /// twice and a broken sequence cancel.
    #[test]
    fn esc_alt_keys_and_broken_sequences_cancel() {
        assert_eq!(prompt(&[b"ab\x1b"]).0, Feed::Cancel);
        assert_eq!(
            prompt(&[b"ab\x1b", b"[Ac\r"]),
            (Feed::Enter, b"abc".to_vec())
        );
        for keys in [&b"a\x1bx"[..], b"\x1b\x1b", b"\x1b[1\x03", b"\x1bO\r"] {
            assert_eq!(prompt(&[keys]).0, Feed::Cancel, "{keys:?}");
        }
    }

    proptest::proptest! {
        /// Typed letters with any arrows, wheel arrows, function keys and
        /// mouse reports between them, split into reads anywhere: the line
        /// holds exactly the letters.
        #[test]
        fn only_typed_letters_reach_the_passphrase(
            parts in proptest::collection::vec(
                proptest::prop_oneof![
                    proptest::strategy::Strategy::prop_map("[a-z0-9]{1,3}", String::into_bytes),
                    proptest::sample::select(vec![
                        b"\x1b[A".to_vec(), b"\x1b[B".to_vec(), b"\x1bOB".to_vec(),
                        b"\x1b[3~".to_vec(), b"\x1b[1;2D".to_vec(),
                        b"\x1b[<0;12;5M".to_vec(), b"\x1b[<65;1;1M".to_vec(),
                    ]),
                ],
                0..20,
            ),
            cut in 0usize..200,
        ) {
            let mut keys: Vec<u8> = parts.concat();
            keys.push(b'\r');
            let cut = cut.min(keys.len() - 1);
            let (fed, line) = prompt(&[&keys[..cut], &keys[cut..]]);
            let typed: Vec<u8> = parts
                .iter()
                .filter(|p| p.first() != Some(&ESC))
                .flatten()
                .copied()
                .collect();
            if typed.is_empty() {
                proptest::prop_assert_eq!(fed, Feed::More, "an empty line waits");
            } else {
                proptest::prop_assert_eq!(fed, Feed::Enter);
                proptest::prop_assert_eq!(line, typed);
            }
        }
    }

    fn typed(keys: &[u8]) -> (LineEditor, Vec<Feed>) {
        let mut line = LineEditor::new();
        let feeds = keys.iter().map(|b| line.feed(*b)).collect();
        (line, feeds)
    }

    fn line_after(keys: &[u8]) -> Vec<u8> {
        typed(keys).0.0.to_vec()
    }

    #[test]
    fn editing_keys() {
        assert_eq!(line_after(b"hunter2"), b"hunter2");
        assert_eq!(line_after(b"hunter2xx\x7f\x7f"), b"hunter2");
        assert_eq!(line_after(b"ab\x08c"), b"ac");
        assert_eq!(line_after(b"garbage\x15pw"), b"pw");
        assert_eq!(line_after(b"\x7f\x7fa"), b"a");
        assert_eq!(line_after(b"a\tb\x1ac"), b"abc");
        // Backspace removes a whole character: 2, 3 and 4 bytes.
        assert_eq!(line_after("pä\x7f".as_bytes()), b"p");
        assert_eq!(line_after("p€\x7f".as_bytes()), b"p");
        assert_eq!(line_after("p😀\x7fq".as_bytes()), b"pq");
    }

    #[test]
    fn enter_and_cancel() {
        let (_, feeds) = typed(b"\rab\r");
        assert_eq!(feeds[0], Feed::More, "an empty Enter is ignored");
        assert_eq!(feeds[3], Feed::Enter);
        assert_eq!(typed(b"\n").1, [Feed::More]);
        assert_eq!(typed(b"a\n").1[1], Feed::Enter);
        assert_eq!(typed(b"a\x03").1[1], Feed::Cancel);
        assert_eq!(typed(b"a\x1b").1[1], Feed::Cancel);
    }

    #[test]
    fn finish_requires_utf8() {
        assert!(typed(b"pw").0.finish().is_ok());
        assert_eq!(
            typed(b"\xff\xfe").0.finish().err(),
            Some(PromptError::NotText)
        );
    }

    // An empty Enter is ignored at a passphrase prompt.
    #[test]
    fn empty_enter_is_ignored() {
        let mut line = LineEditor::new();
        assert_eq!(line.feed(b'\r'), Feed::More);
        line.feed(b'x');
        assert_eq!(line.feed(b'\r'), Feed::Enter);
    }

    // Acceptance: the buffer never reallocates. The 1025th byte is
    // refused; the allocation stays the same one throughout.
    #[test]
    fn buffer_never_reallocates() {
        let mut line = LineEditor::new();
        let (ptr, cap) = (line.0.as_ptr(), line.0.capacity());
        assert_eq!(cap, MAX_PASSPHRASE);
        for _ in 0..MAX_PASSPHRASE {
            assert_eq!(line.feed(b'a'), Feed::More);
        }
        assert_eq!(line.feed(b'a'), Feed::TooLong);
        assert_eq!((line.0.as_ptr(), line.0.capacity()), (ptr, cap));
        let pass = line.finish().ok().unwrap();
        assert_eq!(pass.len_for_test(), MAX_PASSPHRASE);
    }

    // Deleted bytes are zeroed in the spare capacity right away, not only
    // when the buffer is dropped.
    #[test]
    fn deleted_bytes_are_zeroed_at_once() {
        let (mut line, _) = typed(b"secret\x7f\x7f");
        assert_eq!(line.0[..], *b"secr");
        assert_eq!(written_prefix(&mut line, 6), b"secr\0\0");
        line.feed(CTRL_U);
        assert_eq!(written_prefix(&mut line, 6), [0u8; 6]);
    }

    /// The first `n` bytes of the line's allocation, also past its length.
    /// Call only with `n` no larger than the longest the line has been:
    /// bytes beyond that were never written and are uninitialized.
    #[allow(unsafe_code, reason = "test-only check of wiped memory")]
    fn written_prefix(line: &mut LineEditor, n: usize) -> Vec<u8> {
        assert!(n <= line.0.capacity());
        // SAFETY:
        // - The allocation is owned by `line` and outlives this read:
        //   truncate keeps (does not free) the buffer.
        // - Each of the first `n` bytes was initialized: `feed` pushed a
        //   byte there, and truncate's zeroize later wrote 0 over it.
        // - The pointer comes from the Vec, so its provenance covers the
        //   whole allocation, not only the current length.
        unsafe { std::slice::from_raw_parts(line.0.as_ptr(), n).to_vec() }
    }
}
