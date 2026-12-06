//! Startup step 9: the seccomp filter (docs/design/sandboxing.md,
//! section 6; decision 0059). An allowlist: every syscall Crystal makes
//! after this point has a row in docs/reference/syscalls.md, and any
//! other syscall, or an allowed one with other arguments, kills the
//! process. Applied after Landlock, before the passphrase prompt.

use seccompiler::{
    BackendError, BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition,
    SeccompFilter, SeccompRule, TargetArch,
};

use super::{HardenError, errno_of};

/// What happens on a syscall not allowed below: the whole process dies at
/// once (`SIGSYS`), with no handler and no chance to go on.
const MISMATCH: SeccompAction = SeccompAction::KillProcess;

/// Allowed with any arguments (x86_64 numbers, from `libc`). Landlock
/// limits which files `openat` and the others can reach.
const UNCONDITIONAL: &[i64] = &[
    // Files beneath the vault and state directories (vault::atomic_write,
    // public_file, generation, pin); reading keys and drawing (term).
    libc::SYS_openat,
    libc::SYS_read,
    libc::SYS_write,
    libc::SYS_close,
    libc::SYS_fstat,
    libc::SYS_newfstatat,
    libc::SYS_getdents64,
    libc::SYS_renameat2,
    libc::SYS_unlinkat,
    libc::SYS_fsync,
    // Waiting for keys and signals; returning from a signal handler.
    libc::SYS_ppoll,
    libc::SYS_rt_sigreturn,
    // Own pid for the suspend (term::TerminalGuard::suspend).
    libc::SYS_getpid,
    // Randomness and clocks.
    libc::SYS_getrandom,
    libc::SYS_clock_gettime,
    // Memory (musl's allocator under zalloc) and exit.
    libc::SYS_brk,
    libc::SYS_munmap,
    libc::SYS_exit_group,
];

/// The `ioctl` requests rustix makes on the terminal: `TCGETS2` (read the
/// settings), `TCSETS2` (raw mode), `TCSETSF2` (restore, discarding unread
/// keys), `TIOCGWINSZ` (window size) and `TCFLSH` (discard keys typed
/// before a prompt). Everything else, `TIOCSTI` and `TIOCLINUX` included,
/// kills. rustix falls back to `TCGETS` only after an error return, which
/// a kill never gives.
const IOCTL_REQUESTS: &[libc::Ioctl] = &[
    libc::TCGETS2,
    libc::TCSETS2,
    libc::TCSETSF2,
    libc::TIOCGWINSZ,
    libc::TCFLSH,
];

/// Argument `index` equals `value` in its low 32 bits, the part the
/// kernel reads for an `int` or `unsigned int` argument.
fn eq32(index: u8, value: u32) -> Result<SeccompCondition, BackendError> {
    let value = u64::from(value);
    SeccompCondition::new(index, SeccompCmpArgLen::Dword, SeccompCmpOp::Eq, value)
}

/// One rule: all `conditions` must hold.
fn rule(conditions: Vec<SeccompCondition>) -> Result<SeccompRule, BackendError> {
    SeccompRule::new(conditions)
}

/// The syscalls allowed only with certain arguments; within a syscall,
/// any one rule allows it.
fn conditional(own_pid: u32) -> Result<Vec<(i64, Vec<SeccompRule>)>, BackendError> {
    // Bit patterns, not values: ioctl requests are unsigned on the
    // kernel side, while musl declares them as `int`.
    #[expect(clippy::cast_sign_loss, reason = "ioctl requests are bit patterns")]
    let ioctl = IOCTL_REQUESTS
        .iter()
        .map(|&request| rule(vec![eq32(1, request as u32)?]))
        .collect::<Result<Vec<_>, _>>()?;
    // A second terminal fd on resume (std's File::try_clone): musl's
    // fcntl() makes F_DUPFD_CLOEXEC, then sets FD_CLOEXEC on the new fd
    // once more (for old kernels) and ignores the result. Debug builds
    // also check each closed fd with F_GETFD (std's
    // debug_assert_fd_is_open); release builds never do.
    let mut fcntl = vec![
        rule(vec![eq32(1, libc::F_DUPFD_CLOEXEC as u32)?])?,
        rule(vec![
            eq32(1, libc::F_SETFD as u32)?,
            eq32(2, libc::FD_CLOEXEC as u32)?,
        ])?,
    ];
    if cfg!(debug_assertions) {
        fcntl.push(rule(vec![eq32(1, libc::F_GETFD as u32)?])?);
    }
    let sigstop = libc::SIGSTOP as u32;
    // The suspend: SIGSTOP to ourselves only, never to another process.
    let kill = vec![rule(vec![eq32(0, own_pid)?, eq32(1, sigstop)?])?];
    // crypto::scrypt_policy reads the memlock limit of this process; it
    // may never set a limit (the new-limit pointer must be NULL).
    let memlock = libc::RLIMIT_MEMLOCK as u32;
    let prlimit = vec![rule(vec![
        eq32(0, 0)?,
        eq32(1, memlock)?,
        SeccompCondition::new(2, SeccompCmpArgLen::Qword, SeccompCmpOp::Eq, 0)?,
    ])?];
    // age's grease stanza (decision 0093) draws from rand's `ThreadRng`, a
    // thread-local; its first use registers a destructor, and musl blocks
    // the application's signals around that and restores the mask:
    // `SIG_BLOCK`, then `SIG_SETMASK`, with the kernel's 8-byte signal set.
    // Only this thread's own mask can change, and only these two ways
    // (`SIG_SETMASK` can also unblock: harmless, the mask is the calling
    // thread's alone); `SIG_UNBLOCK` and any other size kill. Found by the
    // first save under the filter (the pty tests), not by reading code.
    let sigset_size = 8;
    let rt_sigprocmask = vec![
        rule(vec![
            eq32(0, libc::SIG_BLOCK as u32)?,
            eq32(3, sigset_size)?,
        ])?,
        rule(vec![
            eq32(0, libc::SIG_SETMASK as u32)?,
            eq32(3, sigset_size)?,
        ])?,
    ];
    // Memory for the allocator, never executable: no PROT_EXEC bit.
    let prot_exec = u64::from(libc::PROT_EXEC as u32);
    let mmap = vec![rule(vec![SeccompCondition::new(
        2,
        SeccompCmpArgLen::Dword,
        SeccompCmpOp::MaskedEq(prot_exec),
        0,
    )?])?];
    Ok(vec![
        (libc::SYS_ioctl, ioctl),
        (libc::SYS_fcntl, fcntl),
        (libc::SYS_kill, kill),
        (libc::SYS_prlimit64, prlimit),
        (libc::SYS_mmap, mmap),
        (libc::SYS_rt_sigprocmask, rt_sigprocmask),
    ])
}

/// The filter for a process whose pid is `own_pid`.
fn program(own_pid: u32) -> Result<BpfProgram, BackendError> {
    let rules = UNCONDITIONAL
        .iter()
        .map(|&nr| (nr, Vec::new()))
        .chain(conditional(own_pid)?)
        .collect();
    let filter = SeccompFilter::new(rules, MISMATCH, SeccompAction::Allow, TargetArch::x86_64)?;
    BpfProgram::try_from(filter)
}

/// Builds the filter and applies it to every thread, for good.
pub fn restrict() -> Result<(), HardenError> {
    let own_pid = rustix::process::getpid().as_raw_pid().unsigned_abs();
    let program = program(own_pid).map_err(|_| BUILD_FAILED)?;
    seccompiler::apply_filter_all_threads(&program).map_err(|e| install_failed(&e))
}

/// Building the filter failed (seccompiler's compiler refused a rule).
const BUILD_FAILED: HardenError = HardenError::Seccomp {
    stage: "building the filter",
    errno: None,
};

/// The stage installing the filter failed at, and the kernel's errno if
/// there is one (decision 0096); seccompiler's text is never read.
fn install_failed(e: &seccompiler::Error) -> HardenError {
    use seccompiler::Error as E;
    let (stage, errno) = match e {
        E::Prctl(io) => ("prctl(PR_SET_NO_NEW_PRIVS)", errno_of(io)),
        E::Seccomp(io) => ("installing the filter", errno_of(io)),
        E::ThreadSync(_) => ("giving the filter to every thread", None),
        E::EmptyFilter => ("installing an empty filter", None),
        E::Backend(_) => ("building the filter", None),
    };
    HardenError::Seccomp { stage, errno }
}

/// Debug builds only: make the kernel look as if it had no Landlock, for
/// tests/sandbox.rs. A one-rule filter answers `landlock_create_ruleset`
/// with `ENOSYS`, as a kernel built without Landlock does, and allows
/// everything else; the real sandbox must then refuse to start
/// (decision 0010). Never called outside `--hide-landlock-for-test`.
#[cfg(debug_assertions)]
pub fn hide_landlock_for_test() -> Result<(), HardenError> {
    let enosys = SeccompAction::Errno(libc::ENOSYS as u32);
    let rules = [(libc::SYS_landlock_create_ruleset, Vec::new())]
        .into_iter()
        .collect();
    let filter = SeccompFilter::new(rules, SeccompAction::Allow, enosys, TargetArch::x86_64)
        .map_err(|_| BUILD_FAILED)?;
    let program = BpfProgram::try_from(filter).map_err(|_| BUILD_FAILED)?;
    seccompiler::apply_filter_all_threads(&program).map_err(|e| install_failed(&e))
}

#[cfg(test)]
mod tests {
    use super::super::HardenError;

    // Each seccompiler error names its own stage, with the kernel's errno
    // when there is one.
    #[test]
    fn install_errors_name_their_stage() {
        use seccompiler::Error as E;
        let os = || std::io::Error::from_raw_os_error(libc::EINVAL);
        for (e, want, errno) in [
            (E::Prctl(os()), "prctl(PR_SET_NO_NEW_PRIVS)", true),
            (E::Seccomp(os()), "installing the filter", true),
            (E::ThreadSync(7), "giving the filter to every thread", false),
            (E::EmptyFilter, "installing an empty filter", false),
        ] {
            match install_failed(&e) {
                HardenError::Seccomp { stage, errno: got } => {
                    assert_eq!(stage, want);
                    assert_eq!(got.is_some(), errno, "{want}");
                }
                other => panic!("{other:?}"),
            }
        }
    }

    use super::*;

    /// Every rule is valid and the filter compiles; 24 syscalls in all,
    /// the number docs/reference/syscalls.md lists.
    #[test]
    fn the_filter_compiles_with_24_syscalls() {
        assert!(program(1234).is_ok());
        let conditional = conditional(1234).expect("rules are valid");
        assert_eq!(UNCONDITIONAL.len() + conditional.len(), 24);
    }

    /// The requests that inject keystrokes into the terminal or reach
    /// the console are never allowed. tests/sandbox.rs checks a live
    /// ioctl outside the list (FIONBIO); these two have no safe wrapper.
    #[test]
    fn tiocsti_and_tioclinux_are_not_allowed() {
        assert!(!IOCTL_REQUESTS.contains(&libc::TIOCSTI));
        assert!(!IOCTL_REQUESTS.contains(&libc::TIOCLINUX));
    }
}
