//! Waiting in the main loop (`app.rs`): for keys, a resize, a suspend, an
//! exit signal or a timeout, whichever comes first (`TerminalGuard::wait`),
//! and the idle time auto-lock measures (decisions 0048, 0050). Also the
//! window size and the terminal handle the frame writer draws to.

use std::fs::File;
use std::io::{ErrorKind, Read};

use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::Errno;
use rustix::termios::tcgetwinsize;
// Only `run_until_exit` uses it, a debug-build test hook.
#[cfg(debug_assertions)]
use zeroize::Zeroizing;

use super::signals::{Signals, drain};
use super::{TermError, TerminalGuard};

/// What woke the main loop.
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
pub(super) fn timespec(t: std::time::Duration) -> rustix::event::Timespec {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Decision 0050: sleep counts (the wall clock ran on), and a clock set
    /// back cannot delay a lock (the monotonic clock still counts).
    #[test]
    fn idle_time_is_the_longer_clock() {
        let min = |m: u64| std::time::Duration::from_secs(m * 60);
        // Slept 10 hours after 1 minute idle: locked at once on wake.
        assert_eq!(idle_time(min(1), Some(min(600))), min(600));
        // The clock was set back behind the last key.
        assert_eq!(idle_time(min(4), None), min(4));
        // The clock was set back, but not behind the last key.
        assert_eq!(idle_time(min(4), Some(min(1))), min(4));
        assert!(idle_time(min(1), Some(min(600))) >= crate::screens::app::AUTO_LOCK);
    }
}
