# Syscalls

Every syscall Crystal needs after the sandbox is applied, and why. The
seccomp allowlist ([Startup order and process hardening](../design/startup.md)) must match
this table exactly: no syscall is allowed without a row here.

Add a row in the same change that first needs the syscall. Arguments that are
restricted by the filter (for example `ioctl` request numbers) go in the
"Restriction" column. Keep each table free of blank lines (a blank line ends
a Markdown table) and write flag combinations as comma-separated lists, not
with `|`, which splits cells in many renderers.

## The allowlist

`src/os/harden/seccomp.rs` allows exactly these 24 syscalls after startup
step 9 (decision 0059: before the passphrase prompt); any other kills the
process. The tables below give each use in detail. Collected on this
machine (step S4): the full debug and release test suites ran with the
filter in log mode and the audit log was read, then with
`mprotect`, `mremap`, `madvise`, `futex`, `rt_sigprocmask`,
`sigaltstack` and `exit` left out, which nothing logged. `rt_sigprocmask`
came back with the `age` crate (decision 0093). Six syscalls
are allowed only with certain arguments (step S5, last column).

| Syscall | Who, after the sandbox | Why | Arguments allowed |
| --- | --- | --- | --- |
| `openat`, `read`, `write`, `close`, `fstat`, `newfstatat`, `getdents64`, `renameat2`, `unlinkat`, `fsync` | `unlock`, `vault::atomic_write`, `public_file`, `generation`, `pin`; the terminal | Read and save the vault's files beneath the vault and state directories (Landlock allows nothing else); read keys from and draw to `/dev/tty` | any (Landlock limits the paths) |
| `ppoll` | `term::TerminalGuard::wait`, the prompts | Wait for a key, a signal pipe or a time limit | any |
| `ioctl` | `term` (rustix termios) | Raw mode on and off, window size, discarding typed-ahead keys at a prompt | request `TCGETS2`, `TCSETS2`, `TCSETSF2`, `TIOCGWINSZ` or `TCFLSH` (low 32 bits) |
| `fcntl` | `term::TerminalGuard::engage` on resume after a suspend (`File::try_clone`, through musl's `fcntl()`); in debug builds also std's `debug_assert_fd_is_open` on every fd close | `F_DUPFD_CLOEXEC`: a second terminal fd for the panic hook's restore; musl then sets `FD_CLOEXEC` on it once more. `F_GETFD`: a debug-only check in std, never in release | `F_DUPFD_CLOEXEC`; `F_SETFD` with `FD_CLOEXEC`; debug builds also `F_GETFD` |
| `getpid`, `kill` | `term::TerminalGuard::suspend` | Stop ourselves with `SIGSTOP` after restoring the terminal | `getpid`: none. `kill`: our own pid (taken when the filter is built) and `SIGSTOP` only |
| `rt_sigreturn` | kernel, after signal-hook's handler | Return from a signal handler | none |
| `rt_sigprocmask` | musl, under rand's `ThreadRng`, which the `age` crate uses for its grease stanza at every save ([decision 0093](../decisions.md#0093)) | The thread-local's first use registers its destructor, and musl blocks the application's signals around that, then restores the mask. Without it the first save is killed (found by the pty tests). Only the calling thread's own mask can change | `how` `SIG_BLOCK` or `SIG_SETMASK` (low 32 bits), signal set size 8; `SIG_UNBLOCK` and any other size kill (`SIG_SETMASK` may unblock as well, harmless for a mask that is the calling thread's alone) |
| `getrandom` | `crypto::fill_random`; the `age` crate through the `getrandom` crate (`SysRng`, and rand's `ThreadRng`, seeded from it, for the grease stanza; [decision 0093](../decisions.md#0093)) | Note and vault ids, temp file names, age file keys, nonces, ML-KEM and X25519 randomness, scrypt salts; new block ids chosen in the editor's link suggestions (`editor::suggest::new_id`, 16-byte buffer, [decision 0075](../decisions.md#0075)) | any |
| `clock_gettime` | `session::now`, `term::Idle` | Timestamps and auto-lock (usually answered by the vDSO; the syscall is the fallback) | any |
| `prlimit64` | `crypto::scrypt_policy`, before the first passphrase is used | Read the memlock hard limit, to refuse an scrypt work factor that cannot fit | pid 0, `RLIMIT_MEMLOCK`, new limit NULL (read only) |
| `brk`, `mmap`, `munmap` | musl's allocator, under `zalloc` | Heap memory, including scrypt's 1 GiB | `mmap`: no `PROT_EXEC`. `brk`, `munmap`: any |
| `exit_group` | std, when `main` returns `crystal::run`'s exit code | Exit | any |

| Syscall | Used by | Why | Restriction |
| --- | --- | --- | --- |
| `getdents64` | `vault::atomic_write` (sweep, rustix `Dir`) | List the target's directory to find `.<name>.tmp-<16 hex>` files a killed writer left behind | fd for `.` in the target's directory |
| `openat` | `vault::atomic_write` (sweep) | A separate fd for `.` to list the directory, so the caller's directory fd keeps no read position | target's directory fd, `.`; flags `O_RDONLY`, `O_DIRECTORY`, `O_CLOEXEC` |
| `unlinkat` | `vault::atomic_write` | Remove stale temp files of the same name, and the temp file when a step before the rename fails | target's directory fd, a temp name only; flags 0 |
| `getrandom` | `crypto::fill_random`, from `vault::atomic_write` | 64 random bits for the temp file name | 8-byte buffer, flags 0 |
| `getrandom` | The `age` crate (decision 0093), through the `getrandom` crate 0.4 (musl's `getrandom()`), under `crypto::VaultRecipient::encrypt`, `encrypt_to_passphrase` and `VaultIdentity::generate`; `crypto::fill_random` (rustix) for `Passphrase::generate` and for `crypto::require_kernel_random`, which checks the kernel's generator before every operation that draws random bytes | Every save: a new age file key, payload nonce and ML-KEM-768 + X25519 encapsulation, and age's grease stanza (rand's `ThreadRng`, seeded here); a scrypt salt for `identity.age`; the vault's `pq` identity for `crystal init` and `passwd`; the 14 bytes of a new passphrase ([0097](../decisions.md#0097)). Flags 0, so it blocks until the pool is seeded, and no `/dev/urandom`. The `getrandom` crate's first call probes with a zero-length read (flags 0, allowed); it would fall back to `/dev/urandom` only on `ENOSYS` or `EPERM`, which the filter never answers. If the kernel's generator fails, `require_kernel_random` stops the operation with `CryptoError::RandomFailed` before age draws; age itself would panic, never go on | buffer of up to 64 bytes, flags 0 |
| `openat` | `vault::atomic_write` | Create the temp file in the target's own directory, so the rename needs no Landlock `REFER` (sandboxing 5.2); `O_EXCL` and `O_NOFOLLOW` never open an existing file or follow a link | target's directory fd, `.<name>.tmp-<16 hex>`; flags `O_WRONLY`, `O_CREAT`, `O_EXCL`, `O_NOFOLLOW`, `O_CLOEXEC`; mode 0600 |
| `write` | `vault::atomic_write` | Write the ciphertext (or `VERSION` / `*.gen`) to the temp file; retried on short writes and `EINTR` | temp file fd |
| `fsync` | `vault::atomic_write` | Temp file data on disk before the rename, so the rename never exposes a half-written file after a power loss | temp file fd |
| `renameat2` | `vault::atomic_write` (rustix `renameat_with`, which always uses `renameat2`; plain `renameat` is the old `renameat` syscall on x86_64) | Replace the target with the temp file: the commit point. A symlink at the target name is replaced, not followed | same directory fd for both sides; flags 0 |
| `fsync` | `vault::atomic_write` | Make the rename itself durable | target's directory fd |
| `close` | `vault::atomic_write` | Release the temp file and listing fds | none |
| `openat` | `vault::generation::load` (`public_file::read_bounded`), on every save and at unlock | Open the vault's `.gen` counter; `O_NOFOLLOW` refuses a symlink, `O_NONBLOCK` keeps a FIFO from blocking the open. A missing file (`ENOENT`) means first use | state directory fd, `<vault_id hex>.gen` or `config.gen`; flags `O_RDONLY`, `O_NOFOLLOW`, `O_NONBLOCK`, `O_CLOEXEC` |
| `fstat` | `vault::generation::load` | Refuse anything but a regular file | the counter's fd |
| `read` | `vault::generation::load` | Read at most 22 bytes (the longest valid counter is 21) | the counter's fd |
| `close` | `vault::generation::load` | Release the counter's fd | none |

## Each use, before and inside the sandbox

Every call Crystal makes, with its arguments. Since decision 0059 the
prompts, unlock, the restore question and the session all run inside the
sandbox, so many rows below also run there: the allowlist above is the
authority on what the filter allows, and with which arguments. Calls made
only before it (startup steps 1 to 7, `crystal init`, `crystal rm`, and
the sandbox's own setup) are not in the allowlist: `prctl`, `umask`,
`mlockall`, the `prlimit64` that sets limits, `mkdirat`, `pipe2`,
`rt_sigaction`, `sendto`, `geteuid` and the `landlock_*` calls; any of them
after the sandbox kills the process. Names are the real syscalls, checked
in rustix's linux_raw backend, not the wrapper names.

| Syscall | Used by | Why | Arguments |
| --- | --- | --- | --- |
| `prlimit64` | `harden::lock_down_process` (rustix `setrlimit`) | `RLIMIT_CORE` = 0 soft and hard: no core dumps | pid 0 (self), `RLIMIT_CORE` |
| `prctl` | `harden::lock_down_process` | `PR_SET_DUMPABLE` 0: blocks ptrace and /proc/pid/mem from same-user processes | `PR_SET_DUMPABLE`, 0 |
| `prctl` | `harden::lock_down_process` | `PR_SET_NO_NEW_PRIVS` 1: exec can't gain privileges; required for seccomp | `PR_SET_NO_NEW_PRIVS`, 1 |
| `umask` | `harden::lock_down_process` | New files are owner-only (0o077) | 0o077 |
| `openat` | `harden::refuse_inherited_fds` | List open fds, to refuse any inherited fd above 2: Landlock does not restrict fds opened before it, and closing an fd Crystal does not own needs `unsafe` | `AT_FDCWD`, `/proc/self/fd`; flags `O_RDONLY`, `O_DIRECTORY`, `O_CLOEXEC` |
| `getdents64` | `harden::refuse_inherited_fds` (rustix `Dir`) | Read the fd numbers | `/proc/self/fd` fd |
| `close` | `harden::refuse_inherited_fds` | Release the `/proc/self/fd` fd before any other fd is opened | `/proc/self/fd` fd |
| `prlimit64` | `harden::lock_memory` (rustix `getrlimit`) | Read the memlock hard limit | pid 0 (self), `RLIMIT_MEMLOCK`, no new value |
| `prlimit64` | `harden::lock_memory` (rustix `setrlimit`) | Raise the memlock soft limit to the hard limit | pid 0 (self), `RLIMIT_MEMLOCK` |
| `mlockall` | `harden::lock_memory` | Keep all memory out of swap and hibernation | flags `MCL_CURRENT`, `MCL_FUTURE`, `MCL_ONFAULT` |
| `openat` | `term::Tty::open` | Open the controlling terminal directly instead of trusting stdin/stdout | `AT_FDCWD`, `/dev/tty`; flags `O_RDWR`, `O_CLOEXEC`, `O_NOCTTY`, `O_NOFOLLOW` |
| `openat` | `vault::open_home_subdir`, from `ConfigDir::open` (then `StateDir::open_or_create`) | Open `HOME`, the start of a walk one directory at a time, so no path is resolved again later; `HOME` itself may contain symlinks (`/home` is one on Fedora Atomic) | `AT_FDCWD`, `HOME`; flags `O_PATH`, `O_DIRECTORY`, `O_CLOEXEC` (only walked through, never listed, so SELinux grants no `read` on the home directory) |
| `openat` | `vault::open_home_subdir` | Open `.local`, `share` then `crystal` (vaults, `DataDir`), or `.local`, `state` then `crystal` (state), each relative to its parent's fd; `O_NOFOLLOW` refuses a symlink at any level | parent fd, one name; `.local`, `share` and `state` with `O_PATH`, `O_DIRECTORY`, `O_NOFOLLOW`, `O_CLOEXEC` (walked through and checked with `fstat` only); each `crystal` with `O_RDONLY`, `O_DIRECTORY`, `O_NOFOLLOW`, `O_CLOEXEC` |
| `mkdirat` | `vault::open_home_subdir`, from `StateDir::open_or_create`, and `DataDir::create` for `crystal init` only (which exits before step 8) | Create a missing `.local`, `state` or `crystal` of the state directory, or `.crystal` in `HOME`, each relative to its parent's fd. A normal run never creates `~/.crystal` | parent fd, one name; mode 0700 |
| `fstat` | `vault::open_home_subdir` | Parents (`.local`, `share`, `state`) must be ours and not group- or world-writable; each `crystal` must be ours and mode 0700. Checked on the open fd, not the path | each opened fd |
| `openat` | `vault::format::read_version`, from `VaultDir::open` (unlock, `crystal passwd`, and `init`'s final check) | Open `VERSION` before anything is decrypted; `O_NOFOLLOW` refuses a symlink, `O_NONBLOCK` keeps a FIFO from blocking the open | vault directory fd, `VERSION`; flags `O_RDONLY`, `O_NOFOLLOW`, `O_NONBLOCK`, `O_CLOEXEC` |
| `fstat` | `vault::format::read_version` | Refuse anything but a regular file | the `VERSION` fd |
| `read` | `vault::format::read_version` | Read at most 7 bytes (the longest valid content is 6) | the `VERSION` fd |
| `close` | `vault::format::read_version` | Release the `VERSION` fd | none |
| `geteuid` | `vault::open_home_subdir` | Compare each directory's owner with our uid | none |
| `openat` | `vault::VaultDir::open` (and `open_for_removal` for `crystal rm`), before any prompt | Open the vault directory `NAME` relative to the `~/.crystal` fd; `O_NOFOLLOW` refuses a symlink | data directory fd, the vault name; flags `O_RDONLY`, `O_DIRECTORY`, `O_NOFOLLOW`, `O_CLOEXEC` |
| `fstat` | `vault::VaultDir::open` | The vault directory must be ours and mode 0700 | the vault directory fd |
| `geteuid` | `vault::VaultDir::open` | Compare the owner with our uid | none |
| `newfstatat` | `init::plan` (rustix `statat`, `AT_SYMLINK_NOFOLLOW`) | Refuse an existing vault (or a symlink at its name) before anything is asked or created | data directory fd, the vault name |
| `prlimit64` | `crypto::scrypt_policy` (rustix `getrlimit`), once per run, before the first passphrase is used (`crystal init`, unlock, `passwd`) | Read the `RLIMIT_MEMLOCK` hard limit, so a passphrase file is never decrypted with more scrypt memory than half of the locked-memory budget | pid 0 (self), `RLIMIT_MEMLOCK`, no new value |
| `mkdirat` | `init::create` | Create the vault directory in `~/.crystal` | data directory fd, the vault name; mode 0700 |
| `openat` | `init::create` | Open the new vault directory to write into it | data directory fd, the vault name; flags `O_RDONLY`, `O_DIRECTORY`, `O_NOFOLLOW`, `O_CLOEXEC` |
| `unlinkat` | `init::create`, on failure only | Remove the files, the vault directory and the pin this run created; never anything that existed before | vault directory fd and its four file names; data directory fd and the vault name with `AT_REMOVEDIR`; state directory fd and `NAME.pin` |
| `openat`, `getdents64` | `rm::remove` (rustix `Dir`), for `crystal rm` only, before the sandbox | List the vault directory to find Crystal's own files | vault directory fd, `.`; flags `O_RDONLY`, `O_DIRECTORY`, `O_CLOEXEC` |
| `unlinkat` | `rm::remove`, `vault::pin::remove`, `generation::remove`, for `crystal rm` only, before the sandbox; decision 0078 | Delete the vault's own files (the four vault files, sync conflict copies, atomic-writer temp files), then the directory if nothing else is in it, then its `.gen` and `.pin` | vault directory fd and those names; data directory fd and the vault name with `AT_REMOVEDIR`; state directory fd and the two state files |
| `openat` | `public_file::read_bounded`, from `unlock::unlock` (also for `crystal passwd`), `vault::pin::load` and `vault::generation::load` | Read a vault's `identity.age` and `vault.age`, and the state directory's `.pin` and `.gen` files. Regular files only, with a size limit | vault or state directory fd, the file name; flags `O_RDONLY`, `O_NOFOLLOW`, `O_NONBLOCK`, `O_CLOEXEC` |
| `fstat` | `public_file::read_bounded` | Refuse anything but a regular file; size the buffer once | the file's fd |
| `fstat` | `public_file::read_bounded_with_stamp`, from `unlock::unlock` for `vault.age` | After reading: the stamp (device, inode, size, modification and change times) of exactly the bytes that were decrypted, so a save can tell whether `vault.age` was replaced since (decision 0045) | the file's fd |
| `newfstatat` | `public_file::stamp` (rustix `statat`, `AT_SYMLINK_NOFOLLOW`), from `session::Session::save` | In each save, after sealing and before the first write, refuse when `vault.age` is not the file the session read (Syncthing or a second Crystal replaced it; nothing is merged, decision 0045); after the save, remember the new file | vault directory fd, `vault.age`; flags `AT_SYMLINK_NOFOLLOW` |
| `clock_gettime` | `session::now` (std `SystemTime::now`); `term::Idle` (std `Instant::now` and `SystemTime::now`) | A saved note's `created` and `modified` time, in seconds; the time since the last key, for auto-lock and the `restore` question's limit ([0048](../decisions.md#0048)): the longer of the monotonic clock, so a changed system time cannot delay it, and the wall clock, so time asleep counts ([0050](../decisions.md#0050)). musl may answer both from the vDSO without entering the kernel | `CLOCK_REALTIME`, `CLOCK_MONOTONIC` |
| `read` | `public_file::read_bounded` | Read up to the limit plus one byte | the file's fd |
| `close` | `public_file::read_bounded` | Release the file's fd | none |
| `openat` | `unlock::has_sync_conflict`, at unlock | A separate fd for `.` to list the vault directory | vault directory fd, `.`; flags `O_RDONLY`, `O_DIRECTORY`, `O_CLOEXEC` |
| `getdents64` | `unlock::has_sync_conflict` (rustix `Dir`) | Refuse a `vault.sync-conflict-*.age`: the user keeps one version (nothing is merged, decision 0045) | the listing fd |
| `getrandom` | `crypto::fill_random` (rustix `rand::getrandom`), from `model::NoteId::random`, `model::VaultId::random` | Random ids for new notes and vaults, from the kernel's secure generator; no flags, so it blocks until the pool is seeded instead of returning weak bytes, and needs no `/dev/urandom` file access. In a session, every first save of a `new` note calls it (`session::Session::save`, the note's id), so it runs after the sandbox; it is on the planned seccomp allowlist (startup chapter) | buffer of 16, 17 or 32 bytes, flags 0 |
| `ioctl` | `term::Tty::open` (rustix `isatty`) | Confirm `/dev/tty` is a terminal | `TIOCGWINSZ` only |
| `fcntl` | `term::TerminalGuard::enter` (std `File::try_clone`) | Second terminal fd, kept for `term::restore_terminal` so the panic hook can restore the terminal | `F_DUPFD_CLOEXEC` |
| `ioctl` | `term::TerminalGuard::enter` (rustix `tcgetattr`) | Save the terminal settings to restore on exit | `TCGETS2` (rustix falls back to `TCGETS` only if `TCGETS2` returns an error) |
| `ioctl` | `term::TerminalGuard::enter` (rustix `tcsetattr`, `Now`) | Raw mode: no echo, no line buffering, no signals from keys | `TCSETS2` |
| `ioctl` | `term::restore_terminal`, from the guard's `Drop` or the panic hook (rustix `tcsetattr`, `Flush`) | Restore the saved settings and discard unread input, so keys typed into Crystal never reach the shell | `TCSETSF2` |
| `pipe2` | `term::Signals::register` (rustix `pipe_with`) | Three self-pipes: one for exit signals, one for `SIGTSTP`, one for `SIGWINCH` | `O_CLOEXEC`, `O_NONBLOCK` |
| `fcntl` | `term::Signals::register` (`OwnedFd::try_clone`, and inside signal-hook's `pipe::register`) | One write-end copy per signal (about 45 fds, all close-on-exec); signal-hook sets `FD_CLOEXEC` and `O_NONBLOCK` on it | `F_DUPFD_CLOEXEC`, `F_GETFD`, `F_SETFD`, `F_GETFL`, `F_SETFL` |
| `sendto` | signal-hook `pipe::register` | One zero-byte probe to test whether the fd is a socket; on our pipe it fails with `ENOTSOCK`, and signal-hook uses `write` instead | pipe write end, 0 bytes, `MSG_DONTWAIT` |
| `rt_sigaction` | signal-hook `pipe::register` | Install handlers for every catchable signal whose default kills the process (`term::signals::EXIT_SIGNALS` and real-time signals), so each ends Crystal through the normal exit path; `SIGTSTP` (suspend); and `SIGWINCH` (resize; its default is to ignore, the handler only wakes the loop) | `SIGTERM`, `SIGHUP`, `SIGINT`, `SIGQUIT`, `SIGUSR1`, `SIGUSR2`, `SIGALRM`, `SIGVTALRM`, `SIGPROF`, `SIGXCPU`, `SIGXFSZ`, `SIGIO`, `SIGPWR`, `SIGSTKFLT`, signals 32 to 64 (musl refuses 32 to 34 with `EINVAL`; those stay uncatchable), `SIGTSTP` |
| `ppoll` | `term::TerminalGuard::wait` (rustix `poll`), from the shell's loop (and the debug-only `run_until_exit`) | Wait for a key, an exit signal, a suspend or a resize, at most until auto-lock is due and at most 5 seconds, so a wake from sleep is noticed ([0048](../decisions.md#0048), [0050](../decisions.md#0050)) | `/dev/tty` fd and the three signal pipe read ends; the time left until auto-lock, at most 5 s (none at the passphrase prompts) |
| `ioctl` | `term::TerminalGuard::read_passphrase`, `show_new_passphrase` and `read_public_line` (rustix `tcflush`) | Discard keys typed before the prompt appeared: the terminal echoed them while it was not yet raw, so they must not become part of the passphrase. Before the sandbox: `crystal init` and `rm` only. Inside it ([0059](../decisions.md#0059)): every prompt of `unlock` (the welcome and lock screens, the `restore` question, [0048](../decisions.md#0048)), so `TCFLSH` is in its ioctl allowlist ([Sandboxing](../design/sandboxing.md)) | `/dev/tty` fd, `TCFLSH`, `TCIFLUSH` |
| `ppoll` | `term::TerminalGuard::read_passphrase`, `show_new_passphrase` and `read_public_line` (rustix `poll`) | Wait for a key, an exit signal (which cancels the prompt) or a resize (ignored: the prompt stays as drawn, the keys typed so far are kept, [0058](../decisions.md#0058)); at the `restore` question, also until 5 minutes pass without a key, at most 5 seconds a wait ([0048](../decisions.md#0048), [0050](../decisions.md#0050)) | `/dev/tty` fd, the exit and resize signal pipe read ends; no timeout, except at the `restore` question: the time left, at most 5 s |
| `read` | `term::TerminalGuard::read_passphrase`, `show_new_passphrase` and `read_public_line` | Read passphrase keys (Enter or Esc at a new passphrase), up to 64 bytes at a time into a stack buffer that is wiped on drop | `/dev/tty` fd |
| `write` | `term::TerminalGuard::read_passphrase`, `show_new_passphrase` and `read_public_line` | Clear the alternate screen and draw the prompt; a typed passphrase is never echoed, a generated one is shown once ([0097](../decisions.md#0097)), a public line (the `restore` word, `rm`'s vault name) echoes printable ASCII only | `/dev/tty` fd |
| `read` | `term::TerminalGuard::wait` | Read keys into the caller's buffer; Ctrl+Z is an ordinary key since decision 0045, so only `SIGTSTP` suspends; `run_until_exit` discards them | `/dev/tty` fd |
| `read` | `term::drain`, from `TerminalGuard::wait` and the prompts' `next_keys` | Empty the suspend or resize pipe, so a burst of one signal is handled once and the loop does not spin | suspend or resize pipe read end, non-blocking |
| `ioctl` | `term::TerminalGuard::size` (rustix `tcgetwinsize`), from the viewer loop at start and after each resize or resume | Read the window size for layout; a size of zero falls back to 80 by 24 | `/dev/tty` fd, `TIOCGWINSZ` |
| `write` | `ui::screen::Screen::frame`, through `ui::frame::FrameWriter` | Draw a frame: changed cells, cursor moves and styles only, from a wiped 4 KiB chunk; every symbol is checked for control and BiDi characters first ([decision 0031](../decisions.md#0031)) | `/dev/tty` fd |
| `getpid` | `term::TerminalGuard::suspend` | Own pid, to stop ourselves | none |
| `kill` | `term::TerminalGuard::suspend` (rustix `kill_process`) | Stop ourselves after restoring the terminal; returns once `fg`/`bg` sends `SIGCONT` | own pid only, `SIGSTOP` |
| `write` | exit-signal handler (signal-hook) | Wake the main loop: one byte to the signal pipe (async-signal-safe) | signal pipe write end |
| `rt_sigreturn` | kernel, after any signal handler | Return from the handler | none |
| `write` | `main`, panic hook | Usage text on `--help` (fd 1); error and panic messages (fd 2): Crystal's own sentences, errnos and literal panic messages only, never a source location ([0096](../decisions.md#0096)) | fd 1, fd 2 |
| `write` | `term::TerminalGuard::enter`, `term::restore_terminal` | Enter, clear and leave the alternate screen | `/dev/tty` fds |
| `close` | `Drop` of `term::Tty`, `vault::DataDir`, `vault::StateDir`, `vault::vault_dir::VaultDir` (and the `HOME`, `.local`, `share` and `state` fds of their walks), `term::TerminalGuard` | Release the terminal and directory fds | none |
| `landlock_create_ruleset` | `harden::landlock::restrict` (landlock crate, `Ruleset::default`) | Ask the kernel's Landlock ABI, so a kernel below ABI 10 or without Landlock is refused before anything else ([decisions 0010](../decisions.md#0010), [0077](../decisions.md#0077)) | null attribute, size 0, `LANDLOCK_CREATE_RULESET_VERSION` |
| `landlock_create_ruleset` | `harden::landlock::restrict` (`Ruleset::create`) | Create the ruleset fd: every file-system right up to ABI 10, TCP bind and connect, UDP bind and connect/send, the signal and abstract-socket scopes | ruleset attribute; flags 0 |
| `landlock_add_rule` | `harden::landlock::restrict` (`add_rule`, twice) | Allow read, list, write, truncate, create and remove of files beneath the vault and the state directory | ruleset fd, `LANDLOCK_RULE_PATH_BENEATH`, the vault or state directory fd |
| `prctl` | `harden::landlock::restrict` (the crate's `restrict_self`) | Read, then set `PR_SET_NO_NEW_PRIVS` again (already set in step 2; harmless) | `PR_GET_NO_NEW_PRIVS`, `PR_SET_NO_NEW_PRIVS` 1 |
| `landlock_restrict_self` | `harden::landlock::restrict` (`restrict_self`) | Enforce the ruleset for good, on every thread (step 8, before the passphrase prompt, [decision 0059](../decisions.md#0059)) | ruleset fd; `LANDLOCK_RESTRICT_SELF_TSYNC` |
| `close` | `harden::landlock::restrict` | Release the ruleset fd once enforced | the ruleset fd |

With `MCL_FUTURE`, later `mmap` and `brk` calls are locked by the kernel
automatically; locking adds no syscalls after the sandbox.

Only signal-hook's `low_level::pipe` is used: its `iterator` module
creates a `socketpair` and its `channel` module spawns a thread, both of
which the sandbox kills. Syscalls made by the Rust runtime and musl
before `main` run before the sandbox; those made after it were collected
from the audit log (step S4) and are in the allowlist.
