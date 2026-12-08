//! Everything that talks to Linux: the process hardening and the sandbox
//! (`harden`: rlimits, prctl, mlockall, the environment allowlist,
//! Landlock and seccomp), the terminal (`term`: the controlling tty, raw
//! mode and the alternate screen, signals, the main loop's wait, the
//! passphrase prompt) and the zeroizing global allocator (`alloc`).
//!
//! Trusts the kernel only. Keeps: Crystal reads and writes the terminal
//! through /dev/tty alone, every signal that would end Crystal ends it
//! through the normal exit path (the screen cleared), and the sandbox is
//! in force before the first passphrase prompt (docs/design/startup.md).

pub mod alloc;
pub mod harden;
pub mod term;
