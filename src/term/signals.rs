//! Signals as events (startup step 6; docs/design/startup.md): each
//! signal that would kill or stop Crystal writes a byte to a self-pipe,
//! and the main loop (`super::wait`) or a prompt (`super::prompt`) sees
//! it there. So the terminal is always restored and notes are always
//! zeroized through the normal exit path, never skipped by a kill.

use std::io::{self, ErrorKind};
use std::ops::RangeInclusive;
use std::os::fd::OwnedFd;

use rustix::pipe::{PipeFlags, pipe_with};
use rustix::process::Signal;

use super::TermError;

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
    pub(super) exit: OwnedFd,
    pub(super) suspend: OwnedFd,
    pub(super) resize: OwnedFd,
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

/// Empties a signal pipe, so a burst of one signal is handled once. The
/// read end is non-blocking, so this stops at "would block".
pub(super) fn drain(pipe: &OwnedFd) {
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
