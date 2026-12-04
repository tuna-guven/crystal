//! Process hardening and sandbox: rlimits, prctl, mlockall, env allowlist,
//! tty checks, Landlock and seccomp, applied in the order docs/design/startup.md fixes.

mod landlock;
mod seccomp;

use std::fmt;
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::fd::BorrowedFd;
use std::panic;

use rustix::fs::{CWD, Dir, Mode, OFlags, openat};
use rustix::io::Errno;
use rustix::mm::{MlockAllFlags, mlockall};
use rustix::process::{
    DumpableBehavior, Resource, Rlimit, getrlimit, set_dumpable_behavior, setrlimit, umask,
};
use rustix::thread::set_no_new_privs;

/// Smallest RLIMIT_MEMLOCK Crystal starts with. Below this, a large vault
/// could exhaust locked memory mid-session, and a failed allocation aborts
/// without zeroizing or saving. Half of it holds scrypt at log N 20, so
/// every device at the floor opens every passphrase file
/// (decisions 0026 and 0027, docs/guide/setup.md).
pub const MEMLOCK_FLOOR: u64 = 2048 * 1024 * 1024;

/// A hardening step that failed. Holds only fixed step names and numbers,
/// never any data.
#[derive(Debug)]
pub enum HardenError {
    Syscall {
        step: &'static str,
        errno: Errno,
    },
    MemlockTooLow {
        hard_limit: u64,
    },
    /// Lowest inherited fd number and how many there are. Fd numbers are
    /// not secret.
    InheritedFds {
        lowest: i32,
        count: usize,
    },
    /// The kernel has no Landlock, has it turned off, or is below ABI 10
    /// (decision 0010). The crate cannot tell which without `unsafe`.
    LandlockTooOld,
    /// A Landlock stage after the ABI check failed: which stage and, when
    /// the kernel gave one, its errno (decision 0096). The crate's error
    /// text is never shown.
    Landlock {
        stage: &'static str,
        errno: Option<Errno>,
    },
    /// The kernel took the ruleset but reports it as not fully enforced.
    LandlockNotEnforced,
    /// Building or installing the seccomp filter failed: which stage and,
    /// when the kernel gave one, its errno. The crate's error (syscall
    /// numbers, filter details) is never shown.
    Seccomp {
        stage: &'static str,
        errno: Option<Errno>,
    },
}

impl fmt::Display for HardenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syscall { step, errno } => write!(f, "{step} failed: {errno}"),
            Self::MemlockTooLow { hard_limit } => write!(
                f,
                "RLIMIT_MEMLOCK is {} KiB, need at least {} KiB to keep notes \
                 out of swap; see docs/guide/setup.md",
                hard_limit / 1024,
                MEMLOCK_FLOOR / 1024
            ),
            Self::InheritedFds { lowest, count } => write!(
                f,
                "{count} open file descriptor(s) inherited from the program that \
                 started Crystal, lowest {lowest}; they would stay usable inside \
                 the sandbox. Start Crystal from a plain shell, or close them \
                 (for example: crystal unlock NAME {lowest}>&-)"
            ),
            Self::LandlockTooOld => write!(
                f,
                "this kernel has no Landlock ABI {} or newer (or Landlock is turned \
                 off); Crystal never runs without its full sandbox; see \
                 docs/design/sandboxing.md, section 5.4",
                landlock::REQUIRED_ABI
            ),
            Self::Landlock { stage, errno } => {
                write!(f, "Landlock: {stage} failed")?;
                stage_errno(f, *errno)
            }
            Self::LandlockNotEnforced => {
                write!(f, "Landlock is not fully enforced; Crystal refuses to run")
            }
            Self::Seccomp { stage, errno } => {
                write!(f, "seccomp: {stage} failed")?;
                stage_errno(f, *errno)
            }
        }
    }
}

/// The end of a Landlock or seccomp message: the kernel's errno, if any.
fn stage_errno(f: &mut fmt::Formatter<'_>, errno: Option<Errno>) -> fmt::Result {
    match errno {
        Some(errno) => write!(f, " ({errno}); Crystal refuses to run"),
        None => f.write_str("; Crystal refuses to run"),
    }
}

/// The errno in an `io::Error` a sandbox crate returned, if the kernel
/// gave one; the error's text is dropped.
fn errno_of(e: &io::Error) -> Option<Errno> {
    e.raw_os_error().map(Errno::from_raw_os_error)
}

impl std::error::Error for HardenError {}

fn step_failed(step: &'static str) -> impl FnOnce(Errno) -> HardenError {
    move |errno| HardenError::Syscall { step, errno }
}

/// Startup step 1: replace the default panic hook. The default hook prints
/// the panic message, which could contain note text, and the file and line
/// where it happened. This one prints one line naming the component the
/// panic came from and, only if the message is a compile-time literal, the
/// message (decision 0096); never a path, line or backtrace.
#[expect(clippy::disallowed_methods, reason = "the panic report goes to stderr")]
pub fn install_panic_hook() {
    panic::set_hook(Box::new(|info| {
        // The hook runs before unwinding drops the terminal guard; restore
        // first, or the guard would clear this message off the screen.
        crate::term::restore_terminal();
        let file = info.location().map(|l| l.file());
        // Ignore write errors: panicking inside the hook would abort and
        // skip the Drop impls that zeroize memory.
        let _ = write_panic_report(&mut io::stderr(), file, info.payload());
    }));
}

/// Startup step 2: no core dumps, no ptrace or /proc/pid/mem access by
/// same-user processes, no privilege gain through exec, and new files
/// readable by the owner only. Fails closed on the first error.
pub fn lock_down_process() -> Result<(), HardenError> {
    // Hard limit too, so nothing in the process can raise it again.
    let no_core = Rlimit {
        current: Some(0),
        maximum: Some(0),
    };
    setrlimit(Resource::Core, no_core).map_err(step_failed("setrlimit(RLIMIT_CORE)"))?;
    set_dumpable_behavior(DumpableBehavior::NotDumpable)
        .map_err(step_failed("prctl(PR_SET_DUMPABLE)"))?;
    set_no_new_privs(true).map_err(step_failed("prctl(PR_SET_NO_NEW_PRIVS)"))?;
    // umask cannot fail; it returns the previous mask, which we don't need.
    umask(Mode::RWXG | Mode::RWXO);
    Ok(())
}

/// Startup step 2, last part: refuse to run with any file descriptor above
/// stdin, stdout and stderr already open. Landlock does not restrict fds
/// opened before it, and seccomp allows read and write, so an inherited
/// socket or directory fd would bypass the sandbox; the age plugin would
/// inherit it too. Closing an fd Crystal does not own needs `unsafe`
/// (rustix has no safe close_range), so Crystal fails closed instead.
/// Must run before Crystal opens any fd of its own.
pub fn refuse_inherited_fds() -> Result<(), HardenError> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let fd = openat(CWD, "/proc/self/fd", flags, Mode::empty())
        .map_err(step_failed("open(/proc/self/fd)"))?;
    let own = fd.as_raw_fd();
    let dir = Dir::new(fd).map_err(step_failed("read(/proc/self/fd)"))?;
    let mut names = Vec::new();
    for entry in dir {
        let entry = entry.map_err(step_failed("read(/proc/self/fd)"))?;
        names.push(entry.file_name().to_bytes().to_vec());
    }
    let stray = stray_fds(names.iter().map(Vec::as_slice), own);
    match stray.iter().min() {
        None => Ok(()),
        Some(&lowest) => Err(HardenError::InheritedFds {
            lowest,
            count: stray.len(),
        }),
    }
}

/// Fd numbers from a /proc/self/fd listing that are neither stdio nor
/// `own`, the fd used to read the listing. `.` and `..` are skipped.
fn stray_fds<'a>(names: impl Iterator<Item = &'a [u8]>, own: i32) -> Vec<i32> {
    names
        .filter_map(|name| std::str::from_utf8(name).ok()?.parse::<i32>().ok())
        .filter(|&fd| fd > 2 && fd != own)
        .collect()
}

/// Startup steps 8 and 9 (decision 0059): confine the process for good,
/// before the passphrase prompt. `vault` and `state` are the directory
/// fds of startup step 7. Fails closed: on any error the caller must exit.
pub fn enter_sandbox(vault: BorrowedFd<'_>, state: BorrowedFd<'_>) -> Result<(), HardenError> {
    landlock::restrict(vault, state)?;
    seccomp::restrict()
}

/// Debug builds only: see `seccomp::hide_landlock_for_test`.
#[cfg(debug_assertions)]
pub use seccomp::hide_landlock_for_test;

/// Debug builds only: Landlock without seccomp, for the `landlock-*`
/// sandbox checks (tests/sandbox.rs), which show that Landlock holds on
/// its own. Never called outside `--sandbox-check-for-test`.
#[cfg(debug_assertions)]
pub fn enter_landlock_only_for_test(
    vault: BorrowedFd<'_>,
    state: BorrowedFd<'_>,
) -> Result<(), HardenError> {
    landlock::restrict(vault, state)
}

/// Environment variables Crystal may read (startup step 3). Add a variant
/// only when code needs it; reading anything else is a clippy error
/// (clippy.toml, disallowed-methods).
#[derive(Clone, Copy)]
pub enum EnvVar {
    /// Locates the vault and state directories.
    Home,
}

/// The only place Crystal reads its environment. The environment itself is
/// never modified: `remove_var` is unsafe in edition 2024.
#[expect(clippy::disallowed_methods, reason = "the single allowlisted reader")]
pub fn env_var(var: EnvVar) -> Option<std::ffi::OsString> {
    let name = match var {
        EnvVar::Home => "HOME",
    };
    std::env::var_os(name)
}

/// Startup step 4: lock all current and future memory so plaintext never
/// reaches swap. Fails closed if the memlock limit is below the floor or
/// the kernel refuses.
pub fn lock_memory() -> Result<(), HardenError> {
    // Raising the soft limit up to the hard limit needs no privilege.
    let hard = getrlimit(Resource::Memlock).maximum;
    let raised = Rlimit {
        current: hard,
        maximum: hard,
    };
    setrlimit(Resource::Memlock, raised).map_err(step_failed("setrlimit(RLIMIT_MEMLOCK)"))?;
    check_memlock_floor(hard)?;
    mlockall(MlockAllFlags::CURRENT | MlockAllFlags::FUTURE | MlockAllFlags::ONFAULT)
        .map_err(step_failed("mlockall"))
}

/// `None` means unlimited.
fn check_memlock_floor(hard_limit: Option<u64>) -> Result<(), HardenError> {
    match hard_limit {
        Some(hard_limit) if hard_limit < MEMLOCK_FLOOR => {
            Err(HardenError::MemlockTooLow { hard_limit })
        }
        _ => Ok(()),
    }
}

/// One line: the component the panic came from, and its message only if
/// that is a literal. The location's path and line are never written.
fn write_panic_report(
    out: &mut impl Write,
    file: Option<&str>,
    payload: &dyn std::any::Any,
) -> io::Result<()> {
    let component = panic_component(file);
    match panic_literal(payload) {
        Some(text) => writeln!(
            out,
            "crystal: internal error in {component}: {text}; Crystal stopped"
        ),
        None => writeln!(
            out,
            "crystal: internal error in {component}; Crystal stopped"
        ),
    }
}

/// Where a panic came from, by its location's path segments. Crystal's own
/// crates are built from relative paths (`src/`, `crates/zalloc/src/`), or
/// an absolute one that packaging/build-release.sh remaps to `/crystal/`;
/// crates.io crates sit in a `NAME-VERSION` directory (remapped to
/// `/cargo/registry/src/` in a release build); the standard library under
/// `/rustc/COMMIT/library/`. Only the component's name is returned.
fn panic_component(file: Option<&str>) -> &'static str {
    let Some(file) = file else {
        return "an unknown part of Crystal";
    };
    if file.starts_with("/rustc/") {
        return "the Rust standard library";
    }
    let crate_name = file
        .split('/')
        .zip(file.split('/').skip(1))
        .filter(|(_, next)| *next == "src")
        .find_map(|(dir, _)| crate_name_of(dir));
    match crate_name {
        Some("age" | "age-core") => "age",
        Some(_) => "a library Crystal uses",
        None if !file.starts_with('/') || file.starts_with("/crystal/") => "Crystal",
        None => "a library Crystal uses",
    }
}

/// The NAME of a `NAME-VERSION` directory, the version starting with a
/// digit; `None` for any other directory name.
fn crate_name_of(dir: &str) -> Option<&str> {
    let bytes = dir.as_bytes();
    (1..bytes.len())
        .find(|&i| bytes[i - 1] == b'-' && bytes[i].is_ascii_digit())
        .map(|i| &dir[..i - 1])
}

/// The panic message, only when it is a compile-time literal: `panic!` with
/// no arguments, `unwrap` on `None`, an arithmetic overflow. Such a message
/// is fixed text in the source and cannot carry runtime data. A formatted
/// message (`expect`, an index out of range, `panic!` with arguments) is a
/// `String` and may hold note text, so it is never shown; nor is a literal
/// over 100 characters or with anything but printable ASCII.
fn panic_literal(payload: &dyn std::any::Any) -> Option<&'static str> {
    let text = *payload.downcast_ref::<&'static str>()?;
    let printable = text.bytes().all(|b| (b' '..=b'~').contains(&b));
    (printable && !text.is_empty() && text.len() <= 100).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(file: Option<&str>, payload: &dyn std::any::Any) -> String {
        let mut out = Vec::new();
        write_panic_report(&mut out, file, payload).unwrap();
        String::from_utf8(out).unwrap()
    }

    // decision 0096: the component, a literal message, never a path, a
    // line or a formatted message.
    #[test]
    fn panic_report_names_component_and_literal_only() {
        let age = "/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/age-0.13.0/src/primitives/stream.rs";
        assert_eq!(
            report(Some(age), &"We overflowed the nonce!"),
            "crystal: internal error in age: We overflowed the nonce!; Crystal stopped\n"
        );
        let formatted = String::from("index 7 of note text hunter2");
        let text = report(Some("src/editor/view.rs"), &formatted);
        assert_eq!(
            text,
            "crystal: internal error in Crystal; Crystal stopped\n"
        );

        for (file, component) in [
            (age, "age"),
            (
                "/home/u/.cargo/registry/src/index.crates.io-x/age-core-0.11.0/src/format.rs",
                "age",
            ),
            (
                "/rustc/0123abcd/library/core/src/num/mod.rs",
                "the Rust standard library",
            ),
            (
                "/cargo/registry/src/index.crates.io-x/hpke-0.13.0/src/kem.rs",
                "a library Crystal uses",
            ),
            (
                "/home/u/.cargo/registry/src/index.crates.io-x/rand-0.10.4/src/rng.rs",
                "a library Crystal uses",
            ),
            ("src/crypto.rs", "Crystal"),
            ("crates/zalloc/src/lib.rs", "Crystal"),
            ("/crystal/src/vault.rs", "Crystal"),
            ("/somewhere/else.rs", "a library Crystal uses"),
        ] {
            let text = report(Some(file), &"boom");
            assert_eq!(
                text,
                format!("crystal: internal error in {component}: boom; Crystal stopped\n"),
                "{file}"
            );
            assert!(!text.contains(".rs") && !text.contains('/'), "{text}");
        }
        assert_eq!(
            report(None, &"boom"),
            "crystal: internal error in an unknown part of Crystal: boom; Crystal stopped\n"
        );
        // A literal too long, or not printable ASCII, is left out.
        let long: &'static str = "x123456789".repeat(11).leak();
        for literal in [long, "line\nbreak", "\x1b[2J", "", "pässwort"] {
            assert_eq!(
                report(Some("src/lib.rs"), &literal),
                "crystal: internal error in Crystal; Crystal stopped\n"
            );
        }
    }

    // decision 0096: a sandbox failure names its stage and the kernel's
    // errno, never the crate's text.
    #[test]
    fn sandbox_errors_name_stage_and_errno() {
        let e = HardenError::Landlock {
            stage: "enforcing the ruleset",
            errno: Some(Errno::PERM),
        };
        let text = e.to_string();
        assert!(
            text.starts_with("Landlock: enforcing the ruleset failed (")
                && text.ends_with("); Crystal refuses to run"),
            "{text}"
        );
        let e = HardenError::Seccomp {
            stage: "building the filter",
            errno: None,
        };
        assert_eq!(
            e.to_string(),
            "seccomp: building the filter failed; Crystal refuses to run"
        );
    }

    // What the standard library hands the hook: a literal `panic!`,
    // `unwrap` on `None` and an overflow arrive as `&'static str`; an
    // `expect` and a `panic!` with arguments as `String`, never shown.
    #[test]
    fn std_panic_payloads_are_literal_only_when_fixed() {
        let payload = |f: fn()| {
            let hook = panic::take_hook();
            panic::set_hook(Box::new(|_| {}));
            let caught = panic::catch_unwind(f).unwrap_err();
            panic::set_hook(hook);
            panic_literal(&*caught)
        };
        assert_eq!(payload(|| panic!("a literal")), Some("a literal"));
        assert_eq!(
            payload(|| {
                let _ = std::hint::black_box(None::<u8>).unwrap();
            }),
            Some("called `Option::unwrap()` on a `None` value")
        );
        assert_eq!(
            payload(|| {
                let _ = std::hint::black_box(u8::MAX) + 1;
            }),
            Some("attempt to add with overflow")
        );
        assert_eq!(
            payload(|| {
                let note = std::hint::black_box("hunter2");
                panic!("note {note}");
            }),
            None
        );
        assert_eq!(
            payload(|| {
                let _ = std::hint::black_box(Err::<u8, u8>(7)).expect("literal");
            }),
            None
        );
        assert_eq!(
            payload(|| {
                let v = std::hint::black_box(vec![1u8]);
                let _ = v[std::hint::black_box(3)];
            }),
            None
        );
    }

    // Changes the whole test process (dumpable, rlimit, umask) and this
    // thread (no_new_privs); all of that is harmless for the other tests.
    #[test]
    fn lock_down_process_applies_every_setting() {
        lock_down_process().unwrap();

        let core = rustix::process::getrlimit(Resource::Core);
        assert_eq!((core.current, core.maximum), (Some(0), Some(0)));
        assert_eq!(
            rustix::process::dumpable_behavior().unwrap(),
            DumpableBehavior::NotDumpable
        );
        assert!(rustix::thread::no_new_privs().unwrap());
        // umask can only be read by setting it; set the same value back.
        assert_eq!(umask(Mode::RWXG | Mode::RWXO), Mode::RWXG | Mode::RWXO);
    }

    #[test]
    fn memlock_floor_boundaries() {
        assert!(check_memlock_floor(None).is_ok());
        assert!(check_memlock_floor(Some(MEMLOCK_FLOOR)).is_ok());
        assert!(matches!(
            check_memlock_floor(Some(MEMLOCK_FLOOR - 1)),
            Err(HardenError::MemlockTooLow { .. })
        ));
        assert!(matches!(
            check_memlock_floor(Some(0)),
            Err(HardenError::MemlockTooLow { .. })
        ));
    }

    // Phase 1 acceptance: VmLck is non-zero. On a machine whose limit is
    // below the floor, Crystal must refuse instead; both outcomes are checked.
    #[test]
    fn lock_memory_locks_or_refuses() {
        let hard = getrlimit(Resource::Memlock).maximum;
        let result = lock_memory();
        if hard.is_some_and(|h| h < MEMLOCK_FLOOR) {
            assert!(matches!(result, Err(HardenError::MemlockTooLow { .. })));
        } else {
            result.unwrap();
            assert!(vm_locked_kib() > 0);
        }
    }

    fn vm_locked_kib() -> u64 {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let line = status.lines().find(|l| l.starts_with("VmLck:")).unwrap();
        line.split_whitespace().nth(1).unwrap().parse().unwrap()
    }

    #[test]
    fn stray_fds_ignores_stdio_dots_and_own_fd() {
        let names: [&[u8]; 7] = [b".", b"..", b"0", b"1", b"2", b"3", b"7"];
        assert_eq!(stray_fds(names.into_iter(), 3), vec![7]);
        assert_eq!(stray_fds(names[..6].iter().copied(), 3), Vec::<i32>::new());
    }
}
