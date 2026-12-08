# Roadmap

## Status (2026-12-04)

| Phase | State |
| --- | --- |
| 0 Skeleton and policy | Done |
| 1 Hardening bootstrap and terminal guard | Done |
| 2 Crypto and vault format | Done (#3 to #15); redesigned in step L1 (decision 0032, now 0078): fixed vault location, no config file, `rm`, `check-code`, pins |
| 3 Shell and viewer | Done: the Crystal shell with `ls`, `tags`, `find`, `search`, `view`, `links`, `copy` and completion (`tags`, `find` and `view` folded into `search` since decision 0087); renderer, sanitizer, pager, Crystal's own clipboard (decisions 0031 to 0041); code on a gray background since steps G1 to G5 |
| C Own age code | Done, then undone by PQ: Crystal's own implementation of the age v1 format (`src/age_v1/`, decisions 0042 and 0043) is replaced by the `age` crate itself (decision 0093) |
| 4 Editor | Done (E0 to E7): the editor (decision 0045; brackets close as you type since steps B1 to B6, notes suggested after `[[` since steps W1 to W6, their headings and blocks after `#` and `^` since steps J0 to J8), `edit`, `new` (since folded into `edit`, steps N1 to N5), `mv` with link rewriting, `rm`, saving; the mouse since steps X0 to X6 (decisions 0073, 0074), in the viewer too since steps Q0 to Q5 (decision 0076). Both acceptance checks pass: kill -9 during saves, and the strace check in CI (2026-11-14) |
| P Paste report | Done: a changed paste is reported; pastes stay plain text (decision 0047). Steps P0 to P5 below |
| 5 Memory hygiene and comfort | Done (M0 to M6): the zeroizing allocator, `lock`, auto-lock after 5 minutes, lock on suspend, the cow lock screen (decision 0048), the shell starting at the top (decision 0049). Acceptance: the canary scan finds no note text and no key text in memory after lock |
| 6 Sandbox | Done (S1 to S12; decisions 0059 to 0063; Landlock ABI 10 since LL1 to LL3, decision 0077): Landlock and seccomp entered before the first passphrase prompt, also for `recover` and `check-code`; the section 9 checks as tests, run locally; the SELinux domain `crystal_t`; four fuzz targets, an hour clean; the optional bubblewrap launcher. Skipped by the user: CI (S0) and the `crystal_t` check through the launcher |
| 7 | Dropped (decision 0036) |
| 8 Keys and release | In progress: K0, K1, K4 and R1 to R4 done (decisions 0064 to 0069); both acceptance checks pass (identical hashes, the signature verifies). Next: H0, the hardware-key unlock decision |
| AR Audit and refactor | In progress (steps AR0 to AR11 below): no new features; code made easy to audit, hostile-input tests, hardening |
| PQ age crate, post-quantum vault | Done (steps PQ0 to PQ27 below, decision 0093): the `age` crate 0.13.0 replaces `src/age_v1/`; the vault key is a hybrid ML-KEM-768 + X25519 identity; Go age v1.4.0 opens Crystal's files and Crystal opens Go age's, both ways |
| DH Vaults in `~/.crystal` | Done (steps DH0 to DH7 below, decision 0095): vaults move from `~/.local/share/crystal` to `~/.crystal`; the state stays in `~/.local/state/crystal` |
| EM Errors name their cause | Done (steps EM0 to EM8 below): every age error, Crystal error and panic says what really happened, in one sentence |
| BW Word passphrases | Done (steps BW0 to BW6 below): the generated passphrase is 10 BIP39 words joined by spaces |
| FS Folder layout | Done (steps FS0 to FS9 below, decision 0099): `src/` regrouped into eight layer folders, no behaviour change |

What runs today: `crystal init NAME` creates a vault in
`~/.crystal/NAME` (decision 0095) (a passphrase and no recovery code, decision
0064), `crystal passwd NAME` changes the passphrase and the vault key
(decision 0065), `crystal rm NAME` deletes a vault, and `crystal unlock NAME` unlocks the vault
into the Crystal shell, which knows `ls`, `search`, `links`, `edit`,
`mv`, `rm`, `set`, `help`, `clear`, `lock` and `quit` (or `exit`).
`search` finds notes by text, tag and link, combined (decision 0092),
and `search` alone opens a search panel at the bottom of the shell. Crystal locks by itself after 5 minutes without a key, and when
suspended.
`edit` opens the editor (Ctrl+S saves, Ctrl+E shows the
note rendered in the viewer, the cursor's line where it was, Ctrl+Q saves and closes), creating a missing Markdown note after
"Create it?" in a panel below the output (`rm` asks there too); a note's
type is shown dimmed after every name. In the editor the
mouse places the cursor, selects (drag, double and triple click) and
scrolls; after `[[` it suggests notes to link, filtered as you type; in
live mode a right click opens a menu that inserts Markdown blocks, a
table of the size picked on a grid among them (decision 0085), and
keys never break a live table (decision 0086).
`edit` shows a Markdown note's Markdown styled on every line but the
cursor's, as in Obsidian's live preview (live mode); a text note shows
as written.

## Steps FS0 to FS9 (the source in layer folders: no behaviour change)

Asked 2026-12-08: a folder layout a peer can audit from. `src/` held 22
loose files beside 15 folders, the trust core next to the bracket
auto-close, and `lib.rs` (837 lines) held the startup order, the lock
screens, the `init`, `passwd` and `rm` glue and the debug-only test hooks.
Now `src/` holds only `lib.rs` (the module list and `run`) and `main.rs`;
every module sits in one of eight folders, in the auditing chapter's
reading order, each with a `mod.rs` that says what its layer trusts and
keeps. Method as in AR: function bodies compared with `HEAD` (only
`crate::` paths differ), the same `#[test]` count, proptest seeds moved
with their files, all checks after every step, release clippy too.

| Step | What | Why |
| --- | --- | --- |
| FS0 (done) | This roadmap | Start from a plan |
| FS1 (done) | `checks/`: `hostile_input` (tests only), `fuzz` (fuzz builds only; `crystal::fuzz` kept) | Code never in a release, apart |
| FS2 (done) | `os/`: `harden`, `term`, `alloc` (was `sys`) | Everything that talks to Linux |
| FS3 (done) | `storage/`: `crypto`, `vault` | The crypto boundary and the disk |
| FS4 (done) | `notes/`: `model`, `index` (was `notes`), `session`, `search` (its screen to `screens/search_panel`), `settings` | The unlocked vault in memory |
| FS5 (done) | `md/mod.rs` (was `md.rs`), `ui/mod.rs` (was `ui.rs`) | Untrusted text to safe screen text; drawing |
| FS6 (done) | `screens/`: `app`, `shell`, `commands`, `editor`, `pager` | What the user sees |
| FS7 (done) | `startup/`: the startup order, `lock_screen`, `test_hooks` (out of `lib.rs`), `cli`, `unlock`, `init`, `passwd`, `rm` | The program's order in one place; `lib.rs` short |
| FS8 (done) | Docs: the module tree in the architecture chapter, the auditing chapter's reading order, paths in the other chapters, scripts and comments; decision 0099 | The book matches the code |
| FS9 (done) | Review: bodies, test count, visibility, no new dependency, `unsafe` or syscall | Closes the roadmap |

Not in these steps: the imports that reach up a layer (`md` and `ui`,
`model` to `ui` and `crypto`, `term/wait` to `app`, `notes` and `md`)
show in the new layout; removing them moves types and is a roadmap of its
own if wanted. Earlier roadmap rows and decisions keep the paths they
had.

FS9 review notes (2026-12-08). Checked: all 2071 functions against
`HEAD` with `crate::` paths, visibility and whitespace removed; 6 differ,
each by a path only (`startup::startup`, `notes::index::Notes`, the
`use` lines of one test, the module paths two tests pass to `--exact`
when they run the test binary again, and the example file paths of the
panic report test, whose component is "Crystal" for any relative path);
the same 749 test names and 747 `#[test]`; the same count of
`#[cfg(test)]`, `unsafe`, `derive`, `Display`, `Debug` and print macros
(`cfg(debug_assertions)` and `cfg(fuzzing)` only on the new module
lines); widened visibility only `pub(super)` on the items `startup`
takes from its own parts, and the five moved modules `pub` inside
`startup`, as visible as at the crate root; every proptest seed beside
its source; each filter in `scripts/long-tests.sh` and
`scripts/check-go-age.sh` matches the same tests (two `--exact` paths
updated); `Cargo.toml`, `Cargo.lock`, `clippy.toml`, `deny.toml` and CI
unchanged; release clippy, the fuzz build and `--cfg fuzzing` clean.
Kept: the module `cli` keeps its name (renaming it `args` clashed with
the `args` variable beside it in `startup`).

## Security review AV0 to AV12 (adversaries, 2026-12-06)

The earlier reviews (SR1 to SR7, QA1 to QA9) read the code module by
module. This one starts from the [threat model](../design/threat-model.md):
for each adversary, take what the docs promise and try to break it
against the real binary (release and debug, a scratch `HOME` under
`target/`), then trace each attack to the code that stopped it. Every
finding is fixed with a test that fails on the old code; the attack
scripts themselves are not kept. No fuzz campaigns, no new dependency,
no layer weakened.

| Step | Adversary | Attacks and checks |
| --- | --- | --- |
| AV0 | | This plan; the attack lab (scratch `HOME`, both binaries, a pty driver, canary notes) |
| AV1 | All | Every promise in the threat model, leakage, sandboxing section 9 and storage chapters traced to code and to a test that runs; promises without one, stale text |
| AV2 | A1, age | Foreign, extra or oversized stanzas, an scrypt stanza in `vault.age`, extreme work factors, spliced headers and payloads, reordered or truncated chunks, the states between `passwd`'s writes; the recipient never on disk, screen or in memory after lock |
| AV3 | A1, sync | Rollback across devices, the generation at its maximum, swapped pins, conflict-file names, planted symlinks, FIFOs, hard links and temp-named files, a kill at each `passwd` write; what file sizes reveal |
| AV4 | A2 | No plaintext at rest without strace: a canary session (edit, live, search, paste, copy, lock, auto-lock, suspend, panic, kill during a save), then every file under `HOME` and `TMPDIR` searched; locked memory |
| AV5 | A3, rendering | Escapes, BiDi and OSC 8 tricks in every Markdown construct and every screen (search panel, `[[` popup, block menu, completion, messages); the terminal output parsed for any sequence outside Crystal's own |
| AV6 | A3, resources | Pathological 8 MiB notes and 100 000-note vaults: deep nesting, quadratic paths, peak memory against the locked-memory limit |
| AV7 | A3, input | Paste-end markers, mouse reports and theme replies inside pastes, spoofed replies, typed-ahead answers, invalid UTF-8 |
| AV8 | A4 | Every syscall outside the allowlist, argument-filter edges, Landlock escapes, ways out through the vault directory and the terminal, code that runs before the sandbox, build scripts, deny, audit, vet, reproducible build |
| AV9 | A5 | Binary shadowing, races in `~/.crystal` and the state directory, hostile `HOME`, `TERM` and rlimits, planted files for `init` and `rm` |
| AV10 | A6 | From a second process: ptrace, `process_vm_readv`, every `/proc/pid` file, the pty, signals, `TIOCSTI` |
| AV11 | Memory | The canary memory scan over every screen; passphrase and key text after lock |
| AV12 | | Report, chapters updated, all checks |

Done 2026-12-06. Fixed, each with a test that fails on the old code:
- AV2 (A1): age 0.13.0 parses a header again from its start after each
  line, so a planted `vault.age` or `identity.age` with a large header
  kept unlock busy for minutes to hours, right after the passphrase
  (20 000 stanzas: 6 min; 1 MiB of stanza body: 14 s; 30 MiB: hours).
  `crypto::decrypt` now refuses an age v1 header that does not end
  within 8 KiB (`HeaderTooLarge`, decision 0098); Crystal's own are
  under 4 KiB. Worth reporting to age upstream.
- AV6 (A3): rendering took time growing with the square of a line's
  length: `model::lines::Counter` found the end of a long line again
  for each row it wraps into (8 MiB of one paragraph: 90 to 120 s, the
  vault open and auto-lock waiting); it now keeps the line's end and
  answer (8 MiB: under 5 s). `md::math_fence` read a whole line for
  each `$$` on it (256 KiB of `$`: 1.8 s, 8 MiB: about half an hour,
  viewer and live mode); it now reads only the blanks next to the `$$`
  (8 MiB: 2 s). Decision 0080's linear-time promise holds again; no
  8 MiB shape tried (48 shapes: nesting, brackets, emphasis, tables,
  math, footnotes, callouts, frontmatter, controls) took more than 8 s.

Docs that promised more than the code does, corrected: the environment
allowlist reads only `HOME` (startup step 3 named `TERM`, `COLORTERM`
and the locale; the tmux warning in the leakage table never existed);
startup step 7 still walked `.local/share`; the leakage table's strace
check runs nowhere, so the chapter now names the static evidence; the
accepted leaks now name the vault name (directory, pin file, `ps`) and
the local save counter; A6 now names the terminal device; the sandbox
chapter names the two ways out that code inside the sandbox keeps (files
in the synced vault directory, bytes to the terminal); no Landlock rule
for `/etc/localtime` exists or is needed; the dependencies chapter lists
every crate that runs code at build time.

Tried without findings: the seccomp program run in a BPF interpreter
over every syscall number, the x32 and i386 ABIs and each argument rule's
edges (24 allowed, as documented); spliced, reordered, duplicated,
truncated and extended age payloads, foreign stanzas, scrypt work
factors from 0 to 256; conflict-file names, temp-file sweeps, the
generation counter's limit; hostile rlimits, `HOME` values, inherited
fds, long and passphrase-like names (no message echoes one); from a
second process, every `/proc/pid` file, ptrace and `process_vm_readv`
(all refused but `cmdline`, `status`, `sched`, `limits`, `comm`); the
canary memory scan extended to live mode with tables, callouts, a secret,
undo and redo (clean; the positive control, a leaked editor, was found);
link targets reach OSC 8 only through `Grid::add_link`; no static
constructors in the binary. The note index stays linear (8 MiB of links
or tags: under 1.3 s; 100 000 notes: 0.3 s).

## Security review QA1 to QA9 (2026-12-06; done)

A whole-crate review of what changed since AR11 (the age crate, word
passphrases, `~/.crystal`, scrollbars, error messages), asked without new
refactoring. Passes: QA1 crypto, QA2 vault I/O, QA3 startup and sandbox,
QA4 leakage, QA5 terminal in and out, QA6 editor and viewer, QA7 shell,
search and CLI, QA8 tools, QA9 this record.

Fixed:
- A damaged age header was reported as "not an age v1 file": age gives
  `UnknownFormat` for a stanza or MAC line with a character outside
  base64, so a file that starts with `age-encryption.org/v1` now reads
  `BadHeader` (decision 0096: the real cause). It also made
  `each_damage_reports_its_own_cause` fail about one run in ten (a bit
  flip in random base64); the test now sets characters instead.
- Mutation testing on the changed code of `crypto`, `vault`, `unlock`,
  `passwd`, `init`, `rm` and `session` (187 mutants) found 15 changes no
  test noticed. Most important: which bits each passphrase word takes,
  where a slip would cost most of the 110 bits and still give list words;
  `Passphrase::from_random` is now checked against the BIP39 vectors.
  Also `MAX_LEN` (no reallocation of a passphrase), the `MAX_CIPHERTEXT`
  boundary, every age and postcard error mapping, and two error messages
  no test read. Left, as equivalent or untestable: `eleven_bits`'s `|`
  (no bits overlap), two fuzzing-only lines, `require_kernel_random`
  (a getrandom failure cannot be made in a test), `encrypt`'s capacity
  hint (ciphertext), `normalized`'s early `None` (`None` either way).
- Text that still described the age plugin, which no longer exists
  (decision 0093: no `plugin` feature, no child process at all):
  `architecture.md` (unlock is inside the sandbox), `startup.md`, two
  code comments. The `rt_sigprocmask` comment and `syscalls.md` row now
  say `SIG_SETMASK` may also unblock (only the calling thread's mask).

Checked without findings: no unwrap, expect or panic in production code
(the three `panic!` are debug-only crash hooks, absent from the release
binary, whose strings were searched); every message formats only errnos,
error kinds, fixed text or Crystal's own errors; the `~/.crystal` walk
(fd-relative, no symlinks, owner and mode on the open fd); the scrollbar
arithmetic (no zero divisor, no u16 overflow); the trust-boundary
property tests at 20,000 cases; `zalloc` unchanged since Miri passed; the
release build reproducible (two clean builds, one SHA-256, no home path).

## Steps BW0 to BW6 (age's word passphrase)

Asked 2026-12-04, before the first `crystal init` on the new vault
layout: the generated passphrase takes age's format instead of
Crockford base32. age makes it in `age::cli_common::Passphrase::random`
(what `age -p` and `rage -p` offer for an empty passphrase), behind the
`cli-common` feature, which adds `console`, `is-terminal`, `pinentry`
(it spawns the pinentry program) and `rpassword`: refused, as a feature
pulling in process spawning and a second prompt for no security gain.
Crystal makes the same format itself. Decided with the user:

- age's format, but with spaces between the words (the user's change
  after BW6: age seals any text, so `age -d` opens the file with the
  words as shown; only `age -p`'s suggestions use hyphens): 10 words
  from the BIP39 English list, all lower case, such as
  `orbit velvet cable plunge mixed sugar vacant rookie glove tunnel`.
  2048 = 2^11 words, so 110 bits (Crockford gave 100). At most 89 bytes
  (words are 3 to 8 letters).
- The list is age 0.13.0's `assets/bip39-english.txt`, copied to
  `src/crypto/bip39-english.txt` and embedded with `include_str!`
  (13,116 bytes). Its SHA-256,
  `2f5eed53a4727b4bf8880d8f3f199efc90e58503646d9ff8eff3a2ed3b24dbda`,
  is the published hash of the BIP39 English list; the tests check its
  shape (2048 sorted, unique words, `a`-`z`, 3 to 8 letters, unique in
  their first 4 letters). No dependency is added.
- Drawing: 14 bytes from the kernel's generator (the `getrandom` path
  and its `RandomFailed` check, decision 0093), read as a bit string;
  each word takes the next 11 bits (110 of the 112), so every word is
  equally likely, without rejection or modulo bias. Every buffer is
  `Zeroizing`, the output sized for 89 bytes up front, so no
  reallocation leaves a copy.
- Typing tolerance: case, and any run of spaces or hyphens between
  words (and around them). Input that is 10 list words in another form
  is tried as the canonical form first; anything else, and the canonical
  form itself, is tried as typed (decision 0083's fallback, kept). No
  4-letter prefixes.
- Crockford is dropped entirely: the alphabet, its normalization (O as
  0, I and L as 1) and its tests. A Crockford code typed exactly as
  shown still opens through the as-typed fallback; nothing else names it.
- Shown on one line, exactly as sealed, between the same texts as now
  (the hint reads "case does not matter and hyphens may replace
  spaces"); a
  narrow terminal wraps it itself, so a copy stays one line. Only the
  canonical form is ever written to the screen (`shown_code` keeps
  that check: 10 list words and 9 spaces, nothing else).
- Everything else of 0083 stays: generated only, no type-back, shown
  once until Enter on the alternate screen for at most 5 minutes, Esc or
  the limit writes nothing, `passwd` checks the current passphrase
  first, and the exact text is sealed with scrypt, so age and rage open
  `identity.age` with it.
- The word lookup when normalizing runs on the typed passphrase and its
  time depends on the words; only a same-user process could time it,
  and Crystal is not dumpable, so such a process cannot attach to it
  (docs/design/startup.md, step 2). Accepted, as for the Crockford check
  before.

| Step | Files | What |
| --- | --- | --- |
| BW0 (done) | `docs/development/roadmap.md` | This roadmap |
| BW1 (done) | `docs/decisions.md` | Decision 0097: the generated passphrase is 10 BIP39 English words, as age makes them, joined by spaces; 0083 deleted, 0097 stating all of it still in force; links to 0083 in other entries point at 0097 |
| BW2 (done) | `src/crypto/bip39-english.txt`, `src/crypto.rs` | The list; `Passphrase::generate` (14 bytes, 11 bits a word), `normalized` (case and separators), `shown_code` (canonical form only); `CROCKFORD`, `CODE_SYMBOLS`, `CODE_GROUP` replaced by `WORDS`, `WORD_COUNT`, `MAX_LEN` |
| BW3 (done) | `src/crypto/tests.rs`, `src/unlock/tests.rs` | The list's shape; generated passphrases are canonical, 10 list words, distinct across draws; the bit split covers indices 0 and 2047; normalization cases and its proptests; unlock opens a passphrase typed in upper case or with spaces |
| BW4 (done) | `src/lib.rs`, `src/unlock.rs`, `src/term/prompt.rs`, `tests/common/mod.rs`, `tests/vault.rs`, `tests/startup.rs` | Comments and texts (decision 0097); the pty helper finds the shown words; pty tests init, unlock and passwd with them |
| BW5 (done) | `docs/guide/setup.md`, `docs/design/storage.md`, `docs/design/threat-model.md`, `docs/design/auditing.md`, `docs/reference/syscalls.md` | 10 words and 110 bits instead of 20 symbols and 100 bits; the list and its hash for auditors |
| BW6 (done) | all | Security review, every check in CLAUDE.md |

Results (2026-12-04): the list in the tree hashes to the published
value; the bit-split test sets each of the 110 bits alone and sees
exactly one word change by that bit's weight. The Go age round trips
(`scripts/check-go-age.sh`) now use a passphrase in this form, so Go age
opening a Crystal scrypt file with one is checked; 3 of 3 pass. The
screen's hint now reads "case does not matter and hyphens may replace
spaces" (words need a separator). Security review: the draw is 14
kernel bytes, a `getrandom` failure stops `init` and `passwd` with its
errno before anything is shown or written; each word index is 11 bits,
uniform over 2048, none shared; the random bytes and both outputs are
`Zeroizing`, sized for 89 bytes before the first push (generate writes
at most 10 words of 8 letters and 9 spaces; normalize checks the word
count and length before each push), so no reallocation copies a
passphrase; only 10 list words joined by spaces can reach the screen;
typed input is lower-cased straight into the wiped buffer; the word
lookup's timing depends on the typed words, observable only by a
same-user process, which cannot attach (not dumpable). No dependency,
syscall or `unsafe` was added; 13,116 bytes of list are embedded.

## Steps EM0 to EM8 (every error names its real cause)

Asked 2026-12-04: every error message says what really went wrong, in
age or in Crystal, briefly and in one sentence, and Crystal never goes
on silently after an age error or a panic. Today several causes share
one message: `InvalidHeader`, `InvalidMac`, `UnknownFormat` and a
damaged payload all read "the encrypted file is damaged or not an age
file", and Landlock and seccomp failures read only "failed" (decision
0094). Decided with the user:

- Each cause gets its own variant and sentence. The sentence is
  Crystal's own fixed text, chosen by the age error's variant (or, for
  the payload, by the `io::ErrorKind` age gives); age's message text is
  still never read or formatted. Numbers that describe the cause may
  appear (a scrypt work factor, an errno); note text, names, keys and
  passphrases never.
- A panic names where it happened, `age`, `Crystal`, `the Rust
  standard library` or `a library Crystal uses`, found from its location
  without printing a path or line. It adds the panic's message only when
  that is a compile-time literal (a `&'static str` payload, such as
  age's "We overflowed the nonce!" or Rust's "attempt to add with
  overflow"), at most 100 printable ASCII characters. A formatted
  message (`expect`, an index out of range) can carry runtime data, so
  it is never shown. For example: `crystal: internal error in age: We
  overflowed the nonce!; Crystal stopped`. Decision 0096 replaces 0094
  entirely.
- Distinct messages are no oracle: age's AEAD and header MAC are secure
  against an attacker who sees which check failed (age's own CLI tells
  them apart), and anyone who changed a file knows what they changed.

Messages, `CryptoError` (decryption; an armored file is `BadHeader`):

| age reports | Variant | Message |
| --- | --- | --- |
| `DecryptionFailed`, opening `identity.age` | `WrongPassphrase` | wrong passphrase |
| `DecryptionFailed`, opening `vault.age` (a `pq` identity never gives it) | `AgeUnexpected` | (below) |
| `NoMatchingKeys`, opening `identity.age` | `NoPassphraseStanza` | the file is not encrypted to a passphrase |
| `NoMatchingKeys`, opening `vault.age` (another key, or a damaged `pq` stanza: age cannot tell them apart) | `NotForThisKey` | no stanza in the file opens with this vault's key |
| `ExcessiveWork { required, target }` | `WorkFactorTooHigh` | the passphrase file asks for scrypt work 2^N, above this device's limit 2^M (a higher RLIMIT_MEMLOCK raises it; see docs/guide/setup.md) |
| `InvalidHeader` | `BadHeader` | the age header is malformed |
| `InvalidMac` | `BadMac` | the age header's MAC does not match: the header was changed |
| `UnknownFormat`, on a file that does not start with `age-encryption.org/v1` | `NotAge` | the file is not an age v1 file |
| `UnknownFormat`, on a file that does (age gives it for a stanza or MAC line it cannot parse, such as a character outside base64; found by the QA review) | `BadHeader` | the age header is malformed |
| `Io` (`UnexpectedEof`, in the header or the nonce) | `HeaderTruncated` | the file ends before its encrypted payload starts |
| `Io` (any other kind) | `HeaderReadFailed` | reading the age header failed |
| `KeyDecryptionFailed`, a variant age adds later | `AgeUnexpected` | age reported an error Crystal does not expect here |
| payload read, `UnexpectedEof` | `PayloadTruncated` | the encrypted payload is cut short |
| payload read, `InvalidData` | `PayloadDamaged` | a payload chunk failed authentication: the file was damaged or changed |
| payload read, any other kind | `PayloadReadFailed` | reading the encrypted payload failed |

`CryptoError` (Crystal's own checks, and encryption):

| Cause | Variant | Message |
| --- | --- | --- |
| ciphertext over `MAX_CIPHERTEXT` | `CiphertextTooLarge` | the encrypted file is over Crystal's size limit (32 MiB of notes) |
| an age v1 header that does not end within `MAX_HEADER` (8 KiB; review AV2, decision 0098) | `HeaderTooLarge` | the age header is over Crystal's limit of 8 KiB |
| plaintext over `MAX_PLAINTEXT` | `PlaintextTooLarge` | the vault's contents are over 32 MiB, too large to encrypt |
| `identity.age` opens but holds no `pq` key | `NotAVaultKey` | identity.age opened but holds no valid vault key |
| the kernel's generator fails | `RandomFailed` | the kernel's random generator did not answer; nothing was made or encrypted |
| `MissingRecipients` | `NoRecipients` | no recipients to encrypt to |
| `MixedRecipientAndPassphrase`, `IncompatibleRecipients`, `InvalidRecipientLabels`, `LegacyEncryptionDisabled` | `RecipientsRefused` | age refused to combine these recipients |
| `EncryptedIdentities`, a variant age adds later | `AgeUnexpected` | (as above) |
| writing the encrypted output fails | `EncryptWriteFailed` | writing the encrypted output failed |
| a passphrase that is not UTF-8 (`new` and `generate` never make one) | `PassphraseNotText` | the passphrase is not valid UTF-8 |

The callers keep their prefixes (`identity.age: `, `vault.age: `,
`not saved: `, `cannot make the new vault key: `); unlock still asks
again only after `WrongPassphrase`.

`HardenError`, by stage and errno (matched by the crates' error
variants, their text never shown; scopes are declared before the ABI
check, so a failure there stays `LandlockTooOld`):

| Stage | Message |
| --- | --- |
| Landlock: declaring the rights | Landlock: declaring the access rights failed |
| Landlock: creating the ruleset | Landlock: creating the ruleset failed (ERRNO) |
| Landlock: adding the vault or state rule | Landlock: adding a directory rule failed (ERRNO) |
| Landlock: TSYNC flag | Landlock: applying the ruleset to every thread failed |
| Landlock: `no_new_privs` | Landlock: setting no_new_privs failed (ERRNO) |
| Landlock: enforcing | Landlock: enforcing the ruleset failed (ERRNO) |
| Landlock: a variant a later crate adds | Landlock: a step this landlock crate version added failed |
| seccomp: building the filter | seccomp: building the filter failed |
| seccomp: `prctl(PR_SET_NO_NEW_PRIVS)` | seccomp: prctl(PR_SET_NO_NEW_PRIVS) failed (ERRNO) |
| seccomp: the `seccomp` syscall | seccomp: installing the filter failed (ERRNO) |
| seccomp: another thread (TSYNC) | seccomp: giving the filter to every thread failed |
| seccomp: an empty filter | seccomp: installing an empty filter failed |

Each message ends "; Crystal refuses to run".

| Step | Files | What |
| --- | --- | --- |
| EM0 (done) | `docs/development/roadmap.md` | This roadmap |
| EM1 (done) | `docs/decisions.md` | Decision 0096: every error names its cause in one sentence of Crystal's own text; the panic report as above; 0094 deleted, as 0096 replaces it entirely |
| EM2 (done) | `src/crypto.rs` | The variants and messages above; `map_decrypt_error` and `map_encrypt_error` by variant, the payload by `io::ErrorKind`; still no age text read or formatted |
| EM3 (done) | `src/crypto/tests.rs` | One test per cause (a cut header, a flipped MAC, a flipped payload byte, a truncated payload, an unknown version line, a high work factor, a non-`pq` identity) asserting its own variant; every message one sentence, distinct, without a newline |
| EM4 (done) | callers and their tests: `src/unlock.rs`, `src/vault/format.rs`, `src/passwd.rs`, `src/init.rs`, `src/session.rs`, `src/fuzz.rs`, `tests/vault.rs` | The renamed variants (`Corrupt`, `TooLarge`, `EncryptFailed` are gone); the messages the pty tests check |
| EM5 (done) | `src/harden.rs`, `src/harden/landlock.rs`, `src/harden/seccomp.rs` | The panic report (component and literal); `HardenError` by stage and errno |
| EM6 (done) | `tests/startup.rs`, `src/harden.rs` tests | The forced panic reports `in Crystal` and its literal; a formatted panic shows no message; component detection for age, std and other paths |
| EM7 (done) | every other error type (`OpenVaultError`, `PrivateDirError`, `ReadError`, `VersionError`, `WriteError`, `PinError`, `GenError`, `CodecError`, `PadError`, `RmError`, `TermError`, `TtyError`, `PromptError`, `CliError`, `NameError`, `ParseError`) | Audit: any message that hides its cause gets its own variant or its errno. Changed: `UnlockError::Read` names the file (`cannot read the vault's identity.age (…)`); `CodecError::Malformed` split by postcard's variant into `CutShort`, `BadUtf8`, `BadNumber`, `BadValue`, the rest `Malformed`; `CodecError::Encode` names its stage. The others already name their cause and errno |
| EM8 (done) | docs (leakage, auditing, testing, the age checklist) | Docs, security review, every check in CLAUDE.md |

Results (2026-12-04): a probe showed what age reports for each damage:
a cut anywhere in the header or the 16-byte nonce is `HeaderTruncated`;
a flipped MAC `BadMac`; a nonce, payload or last-byte flip, a cut inside
the last chunk and an appended byte `PayloadDamaged`; a cut at a chunk
boundary or right after the nonce `PayloadTruncated`; a flipped `pq`
stanza body `NotForThisKey` (age's pq identity treats a failed HPKE
`Open` as "not mine", the age spec), so `StanzaFailed` was dropped and a
`DecryptionFailed` from a key file is `AgeUnexpected`. The panic
component test caught `registry/src` matching before `NAME-VERSION/src`;
fixed. Security review: every message is Crystal's own text chosen by
variant; age's, landlock's, seccompiler's and postcard's text is never
read; numbers shown are a scrypt work factor and errnos; the literal
panic message is a `&'static str` payload, at most 100 printable ASCII
characters, and the forced test panic with runtime text prints none of
it; no `let _ =` or `.ok();` was added on an error path, no
`catch_unwind` exists.

## Steps DH0 to DH7 (vaults in `~/.crystal`)

Asked 2026-12-04: vaults live in `~/.crystal/NAME` instead of
`~/.local/share/crystal/NAME` (decision 0078). Decided with the user:

- Vaults only. The state (`NAME.pin`, `<vault_id>.gen`) stays in
  `~/.local/state/crystal`: it must never be synced, or whoever controls
  the sync could roll a vault back together with its counter. So syncing
  or backing up all of `~/.crystal` stays safe.
- No migration, and no code or message about the old folder. Every vault
  there predates the post-quantum key (decision 0093) and is refused
  anyway; it is left alone for the user to delete by hand.

What stays as it is:

- Landlock is unaffected: its rules hold the opened directory fds, not
  paths.
- The walk keeps its checks. `HOME` → `.crystal` is opened with
  `O_NOFOLLOW` and must be the user's with mode 0700; `init` creates it
  with mode 0700. There is one level fewer: `.local` and `share` were
  checked as parents (the user's, not group- or world-writable), and now
  there is no parent between `HOME` and the leaf. `HOME` itself was never
  checked, and whoever can write to it could already rename `.local`, so
  this weakens nothing.
- `XDG_DATA_HOME` is still not read; the location stays fixed.

What changes outside the code: the SELinux policy needs one new
permission. `crystal init` creates `~/.crystal` directly in the home
folder, so `crystal_t` gets `write` and `add_name` on the home directory
(`user_home_dir_t`), with a name-based type transition that gives
`.crystal` the label `crystal_vault_t`. It can create nothing else there:
creating needs the `create` permission on the new entry's type, which
`crystal_t` has only for its own two types. The rule for `.local/share`
(`data_home_t`) goes; `.local` and `.local/state` stay for the state.

| Step | Files | What |
| --- | --- | --- |
| DH0 (done) | `docs/development/roadmap.md` | This roadmap |
| DH1 (done) | `docs/decisions.md` | Decision 0095: vaults in `~/.crystal/NAME`, the state where it is, no migration; 0078 cut to what still holds and naming 0095 |
| DH2 (done) | `src/vault.rs` | `DATA_DIR` is `~/.crystal`; `DataDir` walks `HOME` → `.crystal` with no parents; doc comments and its tests (the levels `init` creates) |
| DH3 (done) | `src/cli.rs`, `src/init.rs`, `src/lib.rs`, `src/rm.rs`, `src/vault/vault_dir.rs`, `src/passwd.rs`, `src/session/tests.rs`, `src/unlock/tests.rs` | The help text, messages and comments; unit-test homes |
| DH4 (done) | `tests/common/mod.rs`, `tests/sandbox.rs`, `tests/startup.rs`, `tests/vault.rs` | The test homes and the paths they check; the test of a symlinked `~/.local/share` goes (`~/.crystal` has no parent), the state's parents keep theirs (`refuses_state_dir_parent_symlink`) |
| DH5 (done) | `packaging/crystal-sandboxed.sh`, `packaging/selinux/crystal.fc`, `packaging/selinux/crystal.te` | The bwrap binds; the label for `~/.crystal`, the home-directory transition above, the `data_home_t` rule gone |
| DH6 (done) | `docs/` (storage, setup guide, sandboxing, startup, syscalls, threat model, leakage, overview, architecture, backups; this file's status) | Every path; a note in the setup guide that the old folder can be deleted |
| DH7 (done) | — | Security review (the walk, SELinux, bwrap, a symlink or a group-writable `~/.crystal` refused); every check in CLAUDE.md; `git grep '\.local/share'` empty except the decision history |

DH7 review (2026-12-04), no findings:

- The walk: `HOME` → `.crystal` with `O_NOFOLLOW`, then owner and mode
  checked on the opened fd, so nothing can be swapped in between the
  check and the use. A symlink at `~/.crystal`, or a mode other than
  0700, is refused, and nothing is ever created through a symlink
  (`dot_crystal_symlink_or_open_mode_is_refused`, `data_dir_checks`).
  `HOME` is followed and not checked, as before. A directory in
  `~/.crystal` that Crystal did not make is never opened as a vault:
  each needs its own mode 0700 and a valid `VERSION`.
- Landlock binds the opened vault and state fds, so another vault in
  `~/.crystal` stays unreachable (`another_vault_is_unreachable`).
- SELinux: the module compiles (`make -f
  /usr/share/selinux/devel/Makefile`, in a scratch copy). The new
  `write` and `add_name` on `user_home_dir_t` cannot create, list,
  rename or remove anything but `.crystal`; refpolicy's
  `userdom_user_home_dir_filetrans` is deliberately not used. Not loaded
  here: installing needs `run0` (the user's step, setup guide).
- bwrap: an empty `~/.crystal` with only the opened vault bound in;
  `sh -n` passes. Not run here (the S10 check was skipped by the user).
- `git grep '\.local/share'` shows only decision history, the dated S10
  check and the setup guide's note on the old folder.

## Steps PQ0 to PQ27 (the age crate and a post-quantum vault key)

Asked 2026-12-04. The `age` crate 0.13.0 (2026-12-01) ships a native
hybrid post-quantum recipient, `age::pq` (`mlkem768x25519`: ML-KEM-768
and X25519 combined as X-Wing), the trigger decision 0003 waited for.
Crystal's own port of age (`src/age_v1/`, decisions 0042 and 0043) would
have to follow every age release by hand and would stay a second, less
reviewed copy of age; it is replaced by the `age` crate itself. Decided
with the user:

- Vault key: a new vault's identity is an `age::pq` identity
  (`AGE-SECRET-KEY-PQ-1…`); `vault.age` is encrypted to its recipient
  (`age1pq1…`). `identity.age` stays sealed with scrypt at log N 20:
  scrypt is symmetric, so no part of the vault depends on X25519 alone.
- No migration: only a `pq` identity is read (anything else in
  `identity.age` is `Corrupt`; no error or text names older keys, user
  2026-12-04), and no X25519 code of age is compiled in
  (its `legacy` and `legacy-decrypt` features stay off). age refuses to
  encrypt one file to an X25519 and a `pq` recipient together, so a
  crash-safe migration would need its own sequence; no vault needed one.
- `src/age_v1/` is deleted with its tests, the CCTV and rage corpora,
  `scripts/import-cctv.sh`, `LICENSES/age-MIT.txt` and `miniz_oxide`;
  age's CI runs the CCTV vectors itself. The tests at Crystal's crypto
  boundary stay; the Go age round trips move to `src/crypto/go_age.rs`.
- No vault authentication of Crystal's own: age does not authenticate
  the writer, but a forger needs the recipient, which never leaves
  Crystal's memory (decision 0044), and the `pq` recipient is anonymous:
  "an attacker can't tell from the age-encrypted file alone if it is
  encrypted to a certain recipient" (age 0.13.0, `age::pq::Recipient`,
  <https://docs.rs/age/0.13.0/age/pq/struct.Recipient.html>; the stanza:
  <https://c2sp.org/age#mlkem768x25519-recipient-stanza>). A signing or
  MAC key would sit in memory beside the recipient, open with the same
  passphrase, and be a construction outside age.

Measured before the start (a scratch copy of Crystal with `age =0.13.0`,
no default features): crates linked into the binary, proc macros left
out, 50 to 123; `Cargo.lock` 79 to 172. Mandatory in age and unused by
Crystal: its translations (`i18n-embed`, `fluent`, `rust-embed`), the
NIST curves of `hpke`'s `nistp` feature (p256, p384, p521,
`crypto-bigint` 0.7.11, no advisory) and `futures` (through
`cookie-factory`). `cargo deny` then needs Apache-2.0 allowed again
(`self_cell` is Apache-2.0 or GPL-2.0-only, and GPL-2.0-only cannot join
GPL-3.0-only), an ignore for RUSTSEC-2026-0374 (`basic-toml` unmaintained,
used only by a build-time proc macro, `i18n-embed-fl`), and a skip for
`thiserror` 1 beside 2. age always adds a random "grease" stanza to a file
without scrypt, so `vault.age`'s header varies by up to about 200 bytes;
the amount is random and says nothing about the notes.

One file per step, approved before the next; a pure deletion is one step
even when it removes several files. `cargo deny` fails from PQ2 to PQ3,
`cargo vet` until PQ4, `cargo test` from PQ5 to PQ8.

| Step | File | What |
| --- | --- | --- |
| PQ0 (done) | `docs/development/roadmap.md` | This roadmap and the review checklist below |
| PQ1 (done) | `docs/decisions.md` | Decision 0093: the `age` crate pinned exactly, `age::pq`, scrypt kept, no migration, no authentication of Crystal's own (0044 holds). Replaces 0003, 0042, 0043 and 0051 (deleted); 0004 cut to what still holds; links to them updated |
| PQ2 (done) | `Cargo.toml` (and `Cargo.lock`) | `age = "=0.13.0"` without default features; `rust-embed` with `debug-embed`, so debug builds never read age's translation files from disk (Landlock denies it, and age unwraps the load). The old primitives stay for now |
| PQ3 (done) | `deny.toml` | Apache-2.0 allowed again, the `basic-toml` ignore, the `thiserror` skip, each with its reason |
| PQ4 (done) | `supply-chain/config.toml` (and `imports.lock`) | `cargo vet`: published audits imported first, an exemption for each crate still unaudited |
| PQ5 (done) | `src/crypto.rs` | The boundary moves to age: `VaultIdentity` and `VaultRecipient` wrap `age::pq`; scrypt through `age::scrypt` at a fixed log N 20 for encryption and the existing decryption cap (log N 22 at most, less with a small memlock limit; decision 0027); decryption through `Decryptor` into `Zeroizing<Vec<u8>>`; every age error matched by variant into `CryptoError`, never formatted; `CryptoError::RandomFailed` when the kernel's generator does not answer (`require_kernel_random`). The API stays, so `init`, `unlock` and `passwd` do not change |
| PQ6 (done) | `src/crypto/tests.rs` | Header shape, round trips, bit flips and truncation, the scrypt policy, size limits, fixed error text, an identity that is not `pq` refused as `Corrupt`; the cross-checks against the age crate and the rage corpus go |
| PQ7 (done) | `src/vault/format.rs` | The size test compares only the payload (the grease stanza varies the header) |
| PQ8 (done) | `src/session/tests.rs` | The canary scan looks for `AGE-SECRET-KEY-PQ-1` |
| PQ9 (done) | `src/fuzz.rs` | The `age` fuzz target goes through `crypto` with a fixed `pq` identity |
| PQ10 (done) | `src/lib.rs` | `mod age_v1` removed |
| PQ11 (done) | `src/age_v1/` | Deleted (3,648 lines) |
| PQ12 (done) | `Cargo.toml` | The seven direct primitive dependencies and `miniz_oxide` removed |
| PQ13 (done) | Deletions | `tests/corpus/age-cctv/`, `tests/corpus/age-rage/`, `scripts/import-cctv.sh`, `LICENSES/age-MIT.txt` |
| PQ14 (done) | `src/crypto/go_age.rs` (and its one-line `mod`) | Ignored tests: `pq` and scrypt files both ways with Go age |
| PQ15 (done) | `scripts/check-go-age.sh` | Runs them; needs `age-keygen -pq` (Go age 1.3 or later) |
| PQ16 (done) | `scripts/long-tests.sh` | The crypto property tests at 1M cases instead of `age_v1` |
| PQ17 (done) | `src/term/prompt.rs` | The X25519 comment at `MAX_PUBLIC_LINE` |
| PQ18 (done) | `fuzz/deny.toml` (and `fuzz/Cargo.lock`) | As PQ3 |
| PQ19 (done) | `docs/design/storage.md` | The `pq` identity, the grease stanza, no migration |
| PQ20 (done) | `docs/design/dependencies.md` | The age crate and what it brings, build-time code included |
| PQ21 (done) | `docs/design/threat-model.md` | "Harvest now, decrypt later" covered; recovery needs age 1.3 or later |
| PQ22 (done) | `docs/design/leakage.md` | The key's text form, the header's random size |
| PQ23 (done) | `docs/design/auditing.md` | Where age is called, what to check on an age update |
| PQ24 (done) | `docs/development/testing.md` | The age conformance section: age's own CI, Crystal's boundary tests, Go age by hand |
| PQ25 (done) | `docs/introduction.md` | The post-quantum sentence |
| PQ26 (done) | `docs/reference/syscalls.md` | `getrandom` now also from age (the `getrandom` crate); any new syscall found in PQ27 |
| PQ27 (done) | — | Security review against the checklist below; every check of CLAUDE.md; the sandbox tests on the host; `check-go-age.sh` by hand; two release builds compared byte for byte; the status above |

Changes on the way (2026-12-04), beyond the table:

- PQ5: age's key generation and encryption panic if the kernel's
  generator fails instead of returning an error. `require_kernel_random`
  draws 32 bytes through the same getrandom syscall (flags 0) before
  `VaultIdentity::generate` and every encryption, and fails with
  `CryptoError::RandomFailed`, so `init`, `passwd` and every save stop
  with a message and write nothing (user 2026-12-04: the kernel's
  generator is strictly required). Should age's own draw fail after the
  check, its panic ends the process: nothing catches panics. The
  decryption cap is the existing policy (log N 22 at most), not 20 as
  first written here.
- PQ5 found by the pty tests: the first save was killed by seccomp.
  rand's `ThreadRng`, which age uses for the grease stanza, calls
  `rt_sigprocmask` on its first use on musl (found with a scratch probe
  that traps `SIGSYS` under Crystal's allowlist and prints the
  arguments; strace is blocked on this host). The filter allows it,
  narrowed to `SIG_BLOCK` and `SIG_SETMASK` with an 8-byte set (user
  2026-12-04, instead of starting the generator before the sandbox);
  24 syscalls, `syscalls.md`, `sandboxing.md`, `startup.md`.
- The error first written for older vaults is gone (user
  2026-12-04): no error, message or constant names the older keys.
- PQ9: fuzz builds take the real scrypt policy with the decryption cap
  lowered to log N 4, so no policy code is dead there.
- PQ16: the crypto round trips fix their own case counts, so the long run
  gets a new property test instead, `crypto::tests::hostile_bytes_are_refused`
  (any bytes, and bytes after a version line, refused without a panic;
  decision 0088), at 200,000 cases: age times scrypt each time a
  passphrase identity is made. `src/hostile_input.rs` points to it.
- PQ18: `fuzz/Cargo.lock` had picked rand 0.10.4; set back to the root
  lock's 0.10.3, so the fuzzed crates are the shipped ones.
- PQ19 to PQ26 also touched `docs/design/architecture.md` (the crypto
  box) and `docs/design/startup.md` (the allowlist count).
- PQ27: within semver, rand 0.10.3 to 0.10.4 (root and fuzz locks; its
  one change is a `serde` check Crystal does not compile) and
  regex-syntax 0.8.11 to 0.8.12 (proptest, tests only); in the fuzz lock
  also cc and find-msvc-tools (build tools of libfuzzer-sys). Both new
  versions are exemptions in `supply-chain/` (`cargo vet regenerate
  exemptions`): their imported audits stop at the old versions.

### Review checklist for the age crate

For PQ27, for a later audit, and again on every age update. Each line
names how to check it.

Dependency and supply chain:

- [ ] `age` is pinned exactly (`=0.13.0`) with `default-features = false`
  and no feature enabled: no `legacy`, `legacy-decrypt`, `plugin`,
  `armor`, `async`, `ssh`, `cli-common` or `web-sys`.
  `cargo tree -e features -i age` shows none.
- [ ] No direct dependency left that Crystal's own code does not use,
  except `rust-embed`, declared only to set age's embedding features;
  the primitives come only through age, held by `Cargo.lock`.
- [ ] `deny.toml` (and `fuzz/deny.toml`) has exactly the three exceptions
  of PQ3, each with its reason, and no other advisory ignore.
- [ ] Every new crate has an imported audit or a listed exemption in
  `supply-chain/`; CI runs `cargo vet --locked`.
- [ ] The crates that run code at build time (proc macros, `build.rs`)
  are listed in the dependencies chapter.
- [ ] Two release builds through `packaging/build-release.sh` are
  identical (`rust-embed` packs files into the binary at compile time).

The crypto boundary (`src/crypto.rs`):

- [ ] Only `src/crypto.rs`, its tests and `src/fuzz.rs` name age:
  `git grep -n 'age::' src` shows nothing else.
- [ ] Every age error is caught and translated: each `EncryptError` and
  `DecryptError` variant maps to a `CryptoError` by `match`; a wildcard
  arm (age's enums may grow) maps to a refusal, never to success.
- [ ] No age error is ever formatted: no `Display`, `Debug`, `to_string`
  or `format!` of an age error, so age's translations (`fluent`) never
  load at run time. `error_messages_are_fixed_text` covers every
  `CryptoError`; none carries text from the input.
- [ ] Size limits (`MAX_CIPHERTEXT`, `MAX_PLAINTEXT`, `MAX_HEADER`) are
  checked before age parses or allocates anything. age 0.13.0 parses
  the header again from its start after every line
  (`Header::read_buffered`), so its time grows with the square of the
  header; on an update, check whether that changed (decision 0098).
- [ ] Decryption uses `Decryptor` and reads into a `Zeroizing<Vec<u8>>`,
  never the simple `age::decrypt` (a plain `Vec`); a failed decryption
  returns no partial plaintext.
- [ ] Truncated files, flipped bits in the header, MAC and any chunk,
  and appended bytes are all refused (tests).
- [ ] scrypt: encryption sets log N 20 (`set_work_factor`), decryption
  caps it at `scrypt_policy().max_decrypt`, log N 22 at most and less
  with a small memlock limit (`set_max_work_factor`, decision 0027);
  age's timed defaults are overwritten before use. A scrypt stanza
  beside any other stanza is refused.
- [ ] The vault identity comes from `age::pq::Identity::generate` (the
  kernel's generator through the `getrandom` syscall); its text form
  lives only in `identity.age`'s plaintext and in wiped buffers.
- [ ] `VaultIdentity` and `VaultRecipient` implement no `Debug`,
  `Display`, `Clone` or `Serialize` (`assert_not_impl!`); the recipient
  is never written, shown, logged or passed on (decision 0044).
- [ ] `vault.age` holds one `mlkem768x25519` stanza (and age's grease);
  `crystal passwd`'s middle write holds two; never an X25519 stanza.
- [ ] An `identity.age` holding anything but a `pq` identity is
  `NotAVaultKey`; no error, message or constant names older key kinds. An
  armored file is refused.
- [ ] `crypto::require_kernel_random` runs before
  `VaultIdentity::generate` and before every encryption (`fn encrypt`),
  so a kernel generator that fails gives `CryptoError::RandomFailed` and
  nothing is made or written. Check that every new caller of age that
  draws random bytes goes through one of those two, and that no
  `catch_unwind` exists (`git grep catch_unwind src`), so age's own
  panic on a failed draw ends the process.
- [ ] No age error goes unseen: every wrapper of `CryptoError`
  (`UnlockError`, `VaultError`, `SaveError`, `PasswdError`, `InitError`)
  shows its message; clippy denies `let_underscore_must_use` and
  `unused_result_ok` in every module an age result passes through
  (`crypto`, `vault`, `unlock`, `session`, `passwd`, `init`,
  `app::editing`), so a new module on that path gets the same block.
  Each age variant has its own `CryptoError` and sentence (decision
  0096): read age's changelog for new `DecryptError`, `EncryptError` or
  payload `io::ErrorKind` uses, and give a new cause its own variant
  rather than let it fall into `AgeUnexpected`. A panic in age prints
  `crystal: internal error in age[: LITERAL]; Crystal stopped` after the
  terminal is restored, with no location, and exits 101
  (`tests/startup.rs`). Within age,
  errors that become `None` (a `pq` stanza that does not open, wrong
  tags) still end as `NoMatchingKeys` or `InvalidHeader`, never as
  success; recheck that on an age update.

Sandbox and memory:

- [ ] No new syscall in the seccomp allowlist without a line in
  `syscalls.md`; the sandbox tests pass on the host.
- [ ] age starts no thread and no process (no `plugin` feature) and opens
  no file (`debug-embed` in debug builds; release builds embed anyway).
- [ ] `rt_sigprocmask` stays allowed only as `SIG_BLOCK` or
  `SIG_SETMASK` with an 8-byte set (`src/harden/seccomp.rs`): age's
  grease stanza draws from rand's `ThreadRng`, whose first use on musl
  blocks and restores signals. Without it the first save is killed (the
  pty tests in `tests/vault.rs` catch it). After an age, rand or musl
  update, check that no other lazy start needs a syscall the filter
  lacks: the pty tests save, `passwd` and lock under the real sandbox.
- [ ] Landlock and the hardening are unchanged; seccomp gained only
  `rt_sigprocmask` (above).
- [ ] The canary scan finds no note text and no `AGE-SECRET-KEY-PQ-1`
  text in memory after lock; `zalloc` is still the global allocator, so
  age's own freed buffers are wiped too.

Format and compatibility:

- [ ] Go age 1.3 or later opens Crystal's `vault.age` and `identity.age`,
  and Crystal opens Go age's `pq` and scrypt files
  (`scripts/check-go-age.sh`).
- [ ] The payload size depends only on the Padmé bucket; the header
  varies only by the grease stanza.
- [ ] An older Crystal given a new vault refuses it and writes nothing.

Documentation:

- [ ] Decisions 0003, 0042, 0043 and 0051 are gone, 0093 states
  everything still in force, and no link points at a deleted entry
  (`git grep -n '#004[23]\|#0003\|#0051' docs`; `mdbook build`).
- [ ] The threat model says what post-quantum protection covers (the
  vault key's encryption; scrypt was never at risk) and what recovery
  needs (age 1.3 or later).

PQ27 result (2026-12-04): every item above checked and holding.
`map_decrypt_error` and `map_encrypt_error` were compared with the
variants age 0.13.0 defines (the `Plugin` ones are not compiled); no age
error is formatted; `git grep catch_unwind src` is empty. Crystal at
`b4f7386` (before PQ), given a `pq` `identity.age` and `vault.age` that
age 0.13 wrote, refuses them as `Corrupt` and `NotForThisKey` at unlock,
before any write (a scratch test in a copy of that commit, not kept).
Two release builds were compared byte for byte.

On every age update: read its changelog for new error variants, changed
default features, new stanza types and zeroization changes; diff the
source with `cargo vet diff`; run this checklist and
`scripts/check-go-age.sh`.

## Steps AS0 to AS15 (combined search, a search panel at the bottom)

Asked 2026-12-03. `search --text`, `--tags` and `--linked` combine; a
note must match every filter given (AND). Decided with the user:

- Shell: `search TEXT` without a flag is refused with a hint
  (`search --text TEXT`). Each flag takes exactly one value, quoted when
  it has spaces (`search --text "release plan" --tags work --linked
  roadmap`), in any order, each flag at most once. A missing value, a
  repeated flag, an unknown flag or a word outside a flag is refused.
- Results: one flag alone prints as today (`--tags` alone lists every
  tag; `--linked NAME` alone shows Outgoing links and Backlinks).
  Combined: the matching notes in one list, with matching lines under
  each when `--text` is given. `--linked` counts both directions, the
  named note itself left out; `--tags` counts tags below the tag (LK7).
- Screen: three stacked fields, Text, Tags and Linked; Tab and Shift+Tab
  move between them, ↑/↓ choose a result. An empty field filters
  nothing. While the focused Tags or Linked field does not name exactly
  one tag or note, the list suggests the ones holding what was typed
  (Enter picks one into the field); a field left unresolved elsewhere
  shows one quiet line and no results. One field alone behaves as its
  kind does today.
- Panel: the screen is drawn at the bottom of the shell, like the
  "Create it?" panel (decision 0033), the shell's output staying
  visible above. It is as tall as its rows need, growing upward up to
  the full screen; then the results scroll.

Nothing new crosses a trust boundary: the same `Needle` (linear
matching), rows of note numbers and byte ranges, each field a
fixed-size zeroizing `Line`, the panel wiped when dropped or on lock.
One file per step; AS1 to AS14 run without stopping (asked
2026-12-03). On the way: `search::text` folded into `filtered` (text
results by shown name everywhere), AS9 and AS10 done before AS8 so the
tests compile, and one pty test drives the panel end to end.

| Step | File | What |
| --- | --- | --- |
| AS0 (done) | `docs/development/roadmap.md` | This roadmap |
| AS1 (done) | `src/search.rs` | `Filter` (text needle, tag, linked note) and `search::filtered`: the notes with the tag (or one below it) and linked either way, then the text match over only those, under the same `MAX_LINES` bounds; results by shown name. Tests |
| AS2 (done) | `src/commands.rs` | The flag parser (one value per flag, each once, no bare words) and printing: one flag as today, combined as one list |
| AS3 (done) | `src/commands/tests.rs` | Parser refusals, each flag alone, the combinations, the `[secret]` rule under combined text |
| AS4 (done) | `src/shell/complete.rs` | Flags complete after any finished flag value; tags after `--tags` and names after `--linked` anywhere in the line; nothing after `--text`. Tests |
| AS5 (done) | `src/shell.rs` | `HELP` for the new syntax; the shell's output drawn above a bottom panel of a given height (shared with the question panel) |
| AS6 (done) | `src/search/screen.rs` | Three fields and focus; keys (Tab fields, ↑/↓ results, Enter opens or picks); finding: suggestions for the focused unresolved field, else the combined results |
| AS7 (done) | `src/search/screen.rs` | `height` and `draw` into the bottom area: rule, title, fields, rule, results, rule, keys; a screen with no room for that shows only the field typed in and the results |
| AS8 (done) | `src/search/screen/tests.rs` (moved out: over 300 lines) | Fields, picks, combinations, heights, small screens, sanitizing |
| AS9 (done) | `src/app.rs` | `Mode::Search` draws the shell above and the panel below |
| AS10 (done) | `src/session/tests.rs` | The canary scan types into each of the three fields |
| AS11 (done) | `tests/vault.rs` | Pty tests use `search --text`; one combined search end to end |
| AS12 (done) | `docs/decisions.md` | Decision 0092 (combined filters, the bottom panel); 0087 cut to what still holds, naming 0092 |
| AS13 (done) | `docs/guide/setup.md` | The guide's search examples |
| AS14 (done) | `docs/design/*.md` | Chapters naming the search syntax or the full-screen search (overview, leakage, dependencies), testing.md; the status above |
| AS15 (done) | — | Security review of AS1 to AS14: no security findings (per-key work stays linear, no new copies of note text, field text drawn through the grid's filter); fixed on the way: `HELP` kept to its old height (two more lines pushed "Commands:" off a 24-row screen), `draw_row` takes one `Rect`, a doc comment rewrapped |

## Steps AR0 to AR11 (audit and refactor: no new features)

Asked 2026-12-02: a pause in features for bug fixing, tests, small
usability fixes and a refactor that makes Crystal easy to audit and to
extend. Each file does one job (at most about 600 lines besides its
tests; a test block over about 300 lines moves to a `tests.rs` beside
it), says in its header what it does, which input it trusts and which
invariants it keeps, and names things plainly. Design patterns only
where they make the code easier to check: newtypes and typestate at
trust boundaries (as `md::safe::SafeText` already is), enums as state
machines, small pure functions for parsers. One step per turn, approved
before the next; refactor steps change no behaviour (function bodies
compared with `HEAD`, tests moved unchanged, the same `#[test]` count,
`PROPTEST_CASES=5000`). A bug found on the way is fixed in a step of its
own.

| Step | What | Why |
| --- | --- | --- |
| AR0 (done) | This roadmap; stale text fixed: the status above (commands removed by 0087), the viewer's module header (`view NAME`) | Start from documents that match the code |
| AR1 (done) | Remove the nine module-wide `expect(dead_code)` attributes left from Phases 2 and 3 (`model`, `vault/format`, `md/safe`, `ui/grid`, `ui/screen`, `ui/widgets`, `ui/layout`, `ui/frame`, `ui/wrap`) and the 12 unused items they hid, or mark test-only ones `cfg(test)` | Unused code is attack surface and reading time; whole-module silencing hides it |
| AR2 | One-off checks, nothing committed: coverage (`cargo llvm-cov`) and mutants (`cargo-mutants`) on `age_v1`, `vault` and `crypto`; Miri on `zalloc`'s tests with a local nightly toolchain | A map of untested branches and undefined behaviour before the code moves; tests are added later only for real gaps |
| AR3 (done: `term` and `notes` split, stale comments fixed; `age_v1`, `vault`, `crypto`, `harden` headers checked and kept) | The security core, one part per step: a `age_v1`; b `vault`; c `crypto`, `unlock`, `passwd`, `init`, `rm`; d `harden`; e `term.rs` split (guard, panic and signals, prompt input); f the input and sanitizing boundary (`shell/keys`, `md/safe`, the `ui/grid` checks); g `session`, and `notes.rs` split (names, links and backlinks, tags, renaming) | What auditors read first: headers, invariants, why-comments, clear names |
| AR4 (done) | Restriction lints, one module per step: `unwrap_used`, `expect_used`, `indexing_slicing`, `arithmetic_side_effects`, `cast_possible_truncation` in `age_v1`, `vault`, `md` and `shell/keys`; `undocumented_unsafe_blocks` in `zalloc`; a decision | A parser fed hostile bytes cannot panic; every failure is a typed error |
| AR5 (done) | Property tests kept, one per trust boundary (about 200 to 400 lines): a pastes into the shell and the editor; b note text with raw HTML and escape sequences through the renderer and live mode (no control byte Crystal did not write reaches the terminal); c terminal replies (OSC 11, mouse reports); d vault and age bytes (an error, never a panic, never note text in it) | No paste or note can run anything, crash Crystal or leak text |
| AR6 (done: not needed, decision 0089) | `PR_SET_MDWE` in `harden.rs`, `syscalls.md`, the sandboxing chapter, a decision | No memory both writable and executable: closes a code-injection path |
| AR7 (done) | Signed commits and tags with the YubiKey SSH keys of 0069; `publish-release.sh` checks the tag with `git verify-tag`; `releasing.md`, a decision | The source's origin is checked, not only the binary's |
| AR8 (done) | `cargo vet` in CI, importing published audits; a `supply-chain/` folder; the dependencies chapter, a decision | Records who reviewed each dependency version |
| AR9 (done) | `SECURITY.md` and an "Auditing Crystal" chapter: trust boundaries, the path of plaintext from decryption to the screen and its wiping, where `unsafe` is, the invariants and the tests that check them | A starting point for peer audits |
| AR10 (done; `live::parse` and `app::run_loop` stay long single functions, for a step of their own) | The large UI files, one per step: `md/render.rs`, `editor/view.rs` (tests out), `editor/live.rs`, `editor/live/layout.rs`, `editor/view/look.rs`, `app.rs`, `pager.rs`, `editor.rs`; `architecture.md` | Maintainability, with the same no-behaviour-change method |
| AR11 (done; mutants still running) | Security review of everything changed; coverage and mutants once more | Closes the roadmap |

AR11 review notes (2026-12-03). Checked: every function moved in AR3 and
AR10 identical to `HEAD` (only rustfmt re-wrapped signatures); `cfg(test)`,
`cfg(debug_assertions)` and `unsafe` unchanged except the test-only
accessors of AR1 and the new test modules; no new `derive`, `Display`,
`Serialize`, `Clone` or print macro; widened visibility only `pub(super)`
inside the split modules; each AR4 rewrite equivalent (`.get()` in
functions that already return `Option`, or on ranges always in bounds;
`Page::link_target` gives `""` past the end, which no caller reaches); the
CI step and the tag check. Fixed: a function-wide `#[expect]` on the four
longest functions (`render::blocks::start` and `end`, `tex::pieces`,
`keys::feed`) would have hidden later indexing there, so their indexes are
`get` now; moved test files had no header; the auditing chapter said the
sandbox tests run by hand and omitted `cargo vet`. Mutants: a real gap at
`decrypt`'s size limit and a `normalized` test whose inputs were refused for
the wrong reason, both fixed and mutation-checked. Accepted: equivalent
mutants (`encrypt`'s recipient cap, also refused by the header writer;
`fitting_log_n` at 2 KiB; `crypto::decrypt`'s size check, repeated in
`age_v1`), `MAX_CIPHERTEXT`'s arithmetic (its 32 MiB test runs in release
builds only), `VaultRecipient`'s wipe on drop (`zalloc` wipes every freed
block anyway), and the flags of the short-lived `HOME` fd in
`open_home_subdir`. Left for a step of their own: `live::parse` (508 lines)
and `app::run_loop` (363), each one long function.

## Steps TF0 to TF14 (live tables: clicks in the right cell, guards, a size picker; done)

Asked 2026-12-01, three parts, in this order.

**Clicks.** A click in a boxed table sometimes put the cursor in the
next cell. `click_boxed` gives each cell after the first the span
` │ ` + its width, so the last padding column of every cell (the space
before its `│`) belongs to the next one; its comment says otherwise.
A probe clicked every screen column of every cell: 288 of 2910 landed
in the next cell, whatever was typed before (typed text only widens
the columns).

**Guards.** In live mode the pipes are hidden, and keys broke tables
without showing it. A probe over every cell's start, middle and end:
Enter split the row (8 of 12), a typed `|` added a column (6 of 12),
Backspace and Delete ate the padding, then the pipe or the line break,
a paste with a line break or a `|` broke the row (9 and 6 of 12), and a
selection across cells or rows, then typing or Delete, merged cells or
cut half the table away. From now on, in a boxed table in live mode
(a Markdown note up to `LIVE_MAX`; the plain editor shows the Markdown
as written and stays as it is):

- Backspace at a cell's text start and Delete at its end do nothing;
  Backspace in an empty row still deletes the row (step TD1).
- A typed `|` goes in as `\|`, GitHub's escaped pipe, shown as `|`.
- Enter goes to the same column one row down (from the header, the
  first body row); in the last row it adds a row first, as Tab does in
  the last cell, the cursor in the new row's cell. It never splits a
  row; a selection in the cell is dropped.
- A paste (Ctrl+V or the terminal's) into a cell: its `|`s go in as
  `\|`; one holding a line break is refused, with a notice, nothing
  changed.
- Typing, Enter, Backspace, Delete, Ctrl+X or a paste over a selection
  that is not inside one cell is refused, with a notice, except: a
  selection of whole body rows (each from its line's start through its
  line break) may be deleted (Backspace, Delete, Ctrl+X), and a
  selection holding the whole table may be deleted or replaced (Ctrl+A
  included), since neither leaves a broken table behind.

Ctrl+C, undo and redo are unchanged. No security benefit; it keeps note
text from being damaged by accident.

**Sizes.** The menu's Table entry opens a grid picker, as in Word
(user's choice over a list of sizes): 6 columns by 6 rows of `□`; moving
the mouse over one fills `■` from the top left to it, and the size shows
under the grid (`3 × 2`: 3 columns, a header and 2 rows); a click
inserts that table, empty, the cursor in its first cell. With keys: →
or Enter on Table enters the grid at 1 × 1, the arrows change the size,
Enter inserts, ← at 1 column goes back to the main menu, Esc closes.
The table's text is made from its size: pipes, spaces, dashes and line
breaks only.

Sizes, about: the click fix 5 lines and 60 of tests; the guards 250
and 150; the grid 300 and 120. One file per step.

| Step | What | Why |
| --- | --- | --- |
| TF0 (done) | `docs/decisions.md`: decision 0086 (a sentence or two: live tables refuse edits that would break them, `\|` escaped, Enter moves down); 0085 says the Table entry is a size grid | The log states what is in force |
| TF1 (done) | `src/editor/view/table.rs`: `click_boxed` gives each cell `│ `, its width and the space after it; on a wrapped row past a cell's last line, a click lands at that line's end (it held the line's end, the last cell's); a test clicks every screen column of every cell of several tables (wide columns, typed text, revealed markup, wrapped cells) and checks the cursor lands in the cell drawn there | Clicks land in the cell under them |
| TF2 (done) | `src/editor/cells/guard.rs` (new): pure checks on the text and the cells: whether a range is inside one cell, whole body rows or the whole table; a cell's edges for Backspace and Delete; `\|` escaping; unit tests and a proptest. Compiles once TF3 registers it | The rules on their own, checked |
| TF3 (done) | `src/editor/cells.rs`: `mod guard`; `Cells::enter`, where Enter goes (the cell below, or a new row like Tab's) | Enter as a move |
| TF4 (done) | `src/editor/motion.rs`: `enter_cell`, as `tab_cell` (one undo step, the table padded) | The editor moves down |
| TF5 (done) | `src/editor.rs`: every key's edit asks the guard (`replace_selection`, `breaks_table`); Backspace and Delete stop at a cell's edge; `\|` typed and pasted (`in_table`, wiped); Enter moves; a `\|` in a `[[link` in a cell is refused (Crystal does not read `[[a\|b]]` yet); `src/editor/brackets.rs`: wrapping a selection asks the guard too (a stress run found a closer put between a `\` and its `\|`) | The guards wired in |
| TF6 (done) | `src/editor.rs` (tests): a proptest that any keys, while the cursor is in a table, keep it one table with every row full, unless the selection held the whole table; the probe's cases as unit tests | Tables survive any typing |
| TF7 (done) | `src/editor/menu.rs`: Table becomes a grid (`Kind::Grid`); the menu keeps the grid's size; `Hit::Grid`; the table's text made from its size (`table(columns, rows)`); keys and mouse; tests | The picker's state |
| TF8 (done) | `src/editor/menu/place.rs`: `place` takes the block's text and cursor, not only fixed text | Made tables go where fixed blocks go |
| TF9 (done) | `src/editor.rs`: inserting a made table (wiped like any inserted text) | The picker inserts |
| TF10 (done) | `src/editor/view/menu.rs`: the grid beside the main box, `■` up to the size, `3 × 2` under it, its cells for `menu_at`; tests | The picker on screen |
| TF11 (done) | `tests/vault.rs`: a pty test: a 3 × 2 table by hover and click; a click on a cell's last column types in that cell; Enter in a cell moves down | The acceptance check, automated |
| TF12 (done) | `docs/guide/setup.md`: the live mode row (guards, Enter) and the menu's grid | The guide matches |
| TF13 (done) | This table and the status text above | |
| TF14 (done) | Security review of TF1 to TF11 (commit 98f6981); every check in CLAUDE.md | Fixed: a table indented four spaces (in a nested list) refused every edit, as its lines alone are no table (the rows now compare as they are, the pipes guard it); Ctrl+X copied a cut the guard then refused (now it asks first); `wrap` copied the selection outside live mode for nothing; `click_boxed` now checks its last-frame ranges against the text (a probe of thousands of edits between a frame and a click found no panic, the row walk stops them first; a test keeps it so) |

Out of scope: a key to clear the selected cells' text, keeping their
pipes (spreadsheets do it; about 80 more lines); `<br>` line breaks
in cells; the guards in the plain editor; reading Obsidian's
`[[note\|alias]]` in tables (links, backlinks, `mv`, the viewer: a
step of its own), so an alias cannot go in a cell yet. A line typed
right under a table, with no blank line between, is a row of it, as
Markdown reads it; the guards look only at the table's own lines.
The guard's shape is each line's unescaped pipes and the table's rows
when parsed; whether a line had text before its first or after its
last pipe was dropped, as typing into a row's missing last cell is
not a change of shape.

## Steps BM0 to BM13 (a right-click menu that inserts Markdown blocks; done)

Asked 2026-12-01: a right click in live mode opens a menu of Markdown
blocks. Hovering over an entry with `▸` opens its submenu: Heading (H1 to
H6), List (bulleted, numbered, task), Callout (note, abstract, info,
todo, tip, success, question, warning, failure, danger, bug, example,
quote, secret; no aliases). The other entries are Table (3 columns, a
header and one empty row), Quote, Code block, Math block (`$$`) and
Divider (`---`). Each submenu entry is drawn in its own look: a heading
in its level's style, a callout on its tint with its icon. Under the
submenu, a short written description of the highlighted entry. A click
or Enter inserts the block. ↑/↓ or j/k move, → or hover opens a
submenu, ← goes back, Esc or a click outside closes; any other key
closes the menu and does what it always does, as with the `[[` list.

The user's choices (after a complexity warning: about 900 to 1100 lines
with tests, no security benefit, usability only): two levels with hover
(option A); right click only, no key for now; the menu does not open on
a line in a fenced code block, a table, the frontmatter or a callout;
live mode only (Markdown notes), not `.txt` notes or the viewer.

The right click places the cursor as a left click does. On an empty line
the block goes there; otherwise it goes on a new line below, after a
blank line. The cursor lands where you type: after `## `, in a callout's
body, in the table's first cell, between a code block's fences.

Security: no dependency, syscall, file or process. The menu holds only
fixed text (labels, descriptions, templates), never note text. It only
inserts: the text before and after the insertion point stays byte for
byte. The insertion goes through the buffer's ordinary edit, so one
Ctrl+Z undoes it and the zeroizing buffer holds it like typed text. The
decoder keeps only the right button's press; its release, a drag with
it, and the right button with a modifier are still dropped, and the
`keys` fuzz target covers the decoder. The menu goes with the editor on
lock and auto-lock, closes on Ctrl+Q and Ctrl+E (as on any key it does
not take), and is drawn again to fit after a resize. In Ptyxis, Shift+right-click
still opens the terminal's own menu. One file per step; a step that
leaves the build red names the step that fixes it.

| Step | What | Why |
| --- | --- | --- |
| BM0 (done) | `docs/decisions.md`: decision 0085 (a sentence or two: right click in live mode opens a menu that inserts fixed Markdown blocks, insert only); 0073's "only the left button" names 0085 | The log states what is in force |
| BM1 (done) | `src/shell/keys.rs`: `MouseEvent::RightPress` (button 2, `M`); the right button's release, drags and modifiers still dropped; the refused-report test moves the right press to the accepted ones and adds its release to the refused | The editor can see a right click |
| BM2 (done) | `src/editor/menu.rs` (new): the catalogue as a fixed table (label, description, template with its cursor offset, or a submenu); `Menu` holds the highlighted entry, the open submenu and its highlight; `key` gives Stay, Insert(template), Close or Pass; unit tests. Compiles once BM4 registers it | The menu as a terminal-free state machine, like the `[[` list |
| BM3 (done) | `src/editor/menu/place.rs` (new): where a template goes in the text (an empty line, or a new line below after a blank line) and where the cursor ends; unit tests and a proptest that the text around the insertion is unchanged | Insertion as a pure function, checked on its own |
| BM4 (done) | `src/editor.rs`: `mod menu`; `Editor` holds `Option<Menu>`; `open_menu(at)` places the cursor and opens it; inserting goes through the buffer's edit (one undo step); `menu()` for drawing; `menu_mouse` for the mouse; a key it does not take (Ctrl+Q, Ctrl+E too) closes it | The editor owns the menu |
| BM5 (done) | `src/editor/suggest.rs`: `key_in` hands keys to an open menu first (any other key closes it and goes on); the mouse reaches it from `app.rs` (`Editor::menu_mouse`), before the view; `Menu::key` takes `&Key` (a paste is not `Copy`) | Keys and the mouse reach the menu |
| BM6 (not needed) | `src/md/callout.rs`: the icon and look of a type made usable outside the module, if they are not already | `md::callout::look` was already public |
| BM7 (done) | `src/editor/view/menu.rs` (new): draws the main box at the click, the submenu beside it (left when there is no room right, moved up to fit), entries in their own style, the description under the submenu; keeps where each entry was drawn for `menu_at(column, row)`; text through `Grid::put_str` | The menu on screen |
| BM8 (done) | `src/editor/view.rs`: `mod menu`; `View::menu_allowed(text, at)` refuses lines in a code block, a table, the frontmatter or a callout, parsed afresh (the last frame may be a key behind), and notes over `LIVE_MAX`; the drawn menu forgotten on the next frame without it | The menu opens only where a block can go |
| BM9 (done) | `src/app.rs`: in live mode a right press opens the menu where allowed; hover (`Move`) and clicks go to it; `draw_menu` after the suggestions; a right press counts as activity for auto-lock | The menu wired in |
| BM10 (done) | `tests/vault.rs`: a pty test right-clicks a line with text, picks Heading ▸ H2 by keys and Callout ▸ Warning by hover and click, saves, and checks the viewer shows both in order; a right click in the callout opens nothing (the `j` after it is typed) | The acceptance check, automated |
| BM11 (done) | `docs/guide/setup.md`: the `edit` row mentions the right-click menu | The guide matches |
| BM12 (done) | This table and the status text above | |
| BM13 (done) | Security review of BM1 to BM10 (commit bc3bf9d); every check in CLAUDE.md | Fixed: sums of rows and columns in `draw_menu` could overflow on a 65535-cell terminal and panic (release builds check overflow); a click read with a key before the next frame could hit a submenu no longer shown (`menu_at` now takes the open menu and hits nothing then); display math over several lines is refused too; a new proptest drives the menu and checks it only inserts (a mutant deleting bytes fails it) |

Out of scope for now: a key that opens the menu, turning an existing
line into a heading or list, wrapping a selection in a callout,
footnotes, inline formatting (bold, highlight), the menu in `.txt`
notes or the viewer.

## Steps QP1 to QP9 (questions as a panel; Markdown only for new notes; done)

Asked 2026-11-30: `edit` of a missing note asked "Create it?", then
"Markdown or text?", on an ordinary prompt line: nothing showed that the
line now answers a question, and any other word ran as a command. Ask in
a small panel at the bottom of the shell instead, as Claude Code does
(`❯ 1. Yes  2. No`; ↑/↓ or j/k, a digit, Enter confirms, Esc or Ctrl+C
cancels). `rm` asks the same way. New notes are always Markdown: the type
question goes. Note types such as agenda or expense tracker may come
later, through the same panel. Existing `.txt` notes still open and edit
as plain text; the vault format is unchanged (decision 0038). User's
choices: `rm` uses the panel with No selected first; "Create it?" has Yes
selected first (a new note exists only once Ctrl+S saves it). No security
benefit lost: no dependency, syscall or file change. Keys that came in
the same read as the command are still dropped, and a paste never
answers, so a pasted `rm NAME⏎` with Enter cannot confirm. The panel
shows only the note's name, as the question line does now. One file per
step; QP2 leaves `app.rs` not building until QP3. The pty tests that made
a text note with `t` now use a Markdown note, or (the mouse test, which
needs the plain editor) a debug-only demo note `todo.txt`, its text
checked by replaying the screen, since demo notes are never saved.

| Step | What | Why |
| --- | --- | --- |
| QP1 (done) | `src/shell/menu.rs` (new): `Menu` holds the question (zeroizing: it holds a name), fixed option labels and the selected one; `key` gives Stay, Chosen(i) or Cancelled (↑/↓, j/k, digits, Enter, Esc, Ctrl+C); `draw` fills the bottom rows (a rule, the question, the options with `❯`, a dim key line); unit tests. It compiles once QP2 registers it | The panel as a terminal-free state machine, like the pager |
| QP2 (done) | `src/shell.rs`: `pub mod menu`; `Shell::ask` opens the panel in place of the prompt row (the scrollback above shrinks); while it is open, keys go to it, a paste is dropped and the typed line is kept; `Action::Chosen(i)` and `Action::Cancelled`; `Action::Empty` removed; `help` for `edit` and `rm` | The shell shows and answers the panel |
| QP3 (done) | `src/app.rs`: `Question` asks through the panel, `Answer` and the type step go; "Create it?" opens the editor on a Markdown note (Yes first), `rm` deletes only on Yes (No first); a declined answer no longer runs as a command; the rest of the batch is still dropped after asking; `reply` tests | The questions use the panel |
| QP3a (done) | `src/commands.rs`: `stored_title` goes (a Markdown title is stored as typed, and `edit` already checked it); `edit todo.txt` says new notes are Markdown | No dead code |
| QP3b (done) | `tests/vault.rs`: the pty tests answer the panel (wait for `confirm`, its key line; Enter, `1`, arrows, Esc); `src/lib.rs`: the demo note `todo.txt` | The acceptance tests follow |
| QP4 (done) | `docs/decisions.md`: 0038 updated in place (new notes are Markdown; `.txt` notes stay plain text); 0033 says the shell asks in a panel | The log states what is in force |
| QP5 (done) | `docs/design/overview.md`: no type chosen at creation | The book matches |
| QP6 (done) | `docs/design/storage.md`: plain text is what an existing `.txt` note is, not a choice | The book matches |
| QP7 (done) | `docs/guide/setup.md`: `edit` and `rm` rows describe the panel | The guide matches |
| QP8 (done) | This table and the status text above | |
| QP9 (done) | Security review of QP1 to QP3 (commit 7421534); every check in CLAUDE.md | No code findings; decision 0033 overstated what typed-ahead keys can do (only those in the command's own read are dropped), reworded |

## Steps CB1 to CB16 (callouts as boxes, not quotes)

Asked 2026-11-29: `> [!note]` and a plain `> ` quote looked alike (the
same `│` bar, only its color told them apart); draw callouts as Obsidian
does, with its icons. The user chose a tinted block over a thick colored
bar. No security benefit and none lost: only fixed symbols and colors are
drawn, no note text is copied, and the escape corpus still shows every
control character as text. No new decision (a look, not a format).
No extra rows above and below the box: live mode keeps the viewer's rows.

| Step | What | Why |
| --- | --- | --- |
| CB1 (done) | `md::callout`: an icon per type (Obsidian's, one column wide, text not emoji: ✎ ▤ ℹ ☑ ✦ ✓ ? ⚠ ✗ ϟ ✱ ≡ ❝ ⚿) and a dark tint per color (17, 23, 22, 94, 130, 52, 53, 237), none code's 236 or a highlight's 58 | One look for the viewer and live mode |
| CB2 (done) | `ui::frame`: the tints' light-theme shades (153, 195, 194, 229, 223, 224, 225, 254), none the selection's, code's or a highlight's | Light themes (0079) |
| CB3 (done) | Viewer: `Container::Callout(tint)`, two tinted spaces for the bar, every part after its column on the tint (code and highlights keep their own), `Page::fills` to the right edge without padding text, blank rows tinted, the icon before the title | The box |
| CB3a to CB3c (done) | `tint` drawn (its `expect` goes); the escape corpus's `callouts.golden` and `highlight.golden`; the pager's ` …` on a folded callout's tint, its tests | One file a step |
| CB4 (done) | Live layout: the same container, tinted pieces, `Line::fill`; a callout's `>` still markup | Live mode as the viewer |
| CB5 (done) | Live: the marker's `[` drawn as the icon, its `!` as the blank | Same columns as the viewer |
| CB6, CB6b (done) | Live look: `Prefix::fill`; the view puts the text on it, fills to the edge past a code box, tints gap rows and the ` …`; a test compares every cell's background with the viewer's | The box in live mode |
| CB6a (done) | `Look::bar` goes: nothing draws a callout's bar | No dead code |
| CB7 (done) | Setup guide: `view` and `edit --live` | The book states what is drawn |
| CB8 (done) | This table | |
| CB9 (done) | Security review; every check in CLAUDE.md | No findings; `cargo audit` and `cargo deny` flagged RUSTSEC-2026-0620, published that day |
| CB10 (done) | `Cargo.lock`: `curve25519-dalek` 5.0.0 to 5.1.0 | RUSTSEC-2026-0620 (AVX-512 backend; X25519 and Crystal's build unaffected); the checks pass |
| CB11 (done) | Decision 0051 notes the version and why | Crypto versions are recorded there |
| CB12, CB13 (done) | Live layout: `Line::gap_fill`, the tint around a block before it opens; `Look::gap_fill` | The gap before a callout opened right after a block was on the new callout's tint |
| CB14 (done) | Live boxed tables in a callout: borders, `│`s, padding and text on its tint, to the right edge | They were untinted, the viewer's are not |
| CB15 (done) | The view: gap rows on `gap_fill`, table borders to the edge; the cell-by-cell test adds both cases | Live mode as the viewer |
| CB16 (done) | This table | |
| CB17 (done) | Security review of CB10 to CB15; every check in CLAUDE.md | No findings |

## Steps LK0 to LK9 (Obsidian parity: Markdown links to notes, aliases, nested tags)

Asked by the user (2026-11-29), after comparing Obsidian's Markdown with
Crystal's: the three gaps that decide whether links, backlinks and tags
work the same in Crystal as in a vault Obsidian wrote. The rule of
decision 0080 holds: only what Obsidian already does, no syntax of
Crystal's own. Link targets name notes in the vault, never files: a path
in a link is looked up among the notes' names, nothing is opened, so
`../` cannot leave the vault (there is nothing outside it to reach).
Points marked *check* are confirmed against Obsidian's help in their
step before code is written. About 650 lines and 400 of tests; LK5 (`mv`)
is the largest and the most delicate.

| Step | What | Check |
| --- | --- | --- |
| LK0 (done) | Decision 0082 written first, as the target (checked against Obsidian's help, 2026-11-29: Markdown links percent-encoded with `.md` optional, folder paths from the vault's top; `aliases` a list, an alias chosen in the suggestions written `[[Note\|alias]]`; `tag:a` matching `#a/b`; tags ignoring case, shown as first written): Markdown links to notes count as `[[links]]` do (followed, indexed, listed by `links`, rewritten by `mv`); aliases are offered by the `[[` suggestions and written `[[Title\|alias]]`, as in Obsidian, and are no link targets of their own (a bare `[[alias]]` stays broken there too); a nested tag counts for each tag above it. Docs only | `mdbook build` |
| LK1 (done) | `md::notelink::note_link`: which links are note links. A destination that is not empty, does not start with `//` and has no scheme (`letters:` before the first `/`, `#` or `?`): `[t](plan.md)`, `[t](work/plan.md#Heading)`, `[t](plan)` without `.md` (Obsidian's help), `[t](<my plan.md>)` (CommonMark's form; the parser gives it without brackets), `[t](#Heading)` in the same note (as `[[#Heading]]`). Each `%XX` decoded into zeroizing memory, a `%` without two hex digits kept as written, one that does not decode to UTF-8 no note link. The result a `[[link]]`'s target, `path#fragment`. A path whose last part ends in another extension (`pic.png`, `report.pdf`, a text note's `todo.txt`) is marked `file`: Crystal has no attachments, so LK2 counts such a link only when a note has that name, and an image or PDF never shows as a broken link. Pure, no index yet (`expect(dead_code)` until LK2). About 90 lines and 60 of tests | Table tests from Obsidian's examples; a property test that decoding never panics and every `%XX` round-trips |
| LK2 (done) | Resolving and indexing (`Notes::find_path`, `resolve_link`): Obsidian's help names its three link formats but not how it resolves them, so Crystal's order, which finds each: first relative to the linking note's folder (a same-folder `plan.md`, as the relative format writes it); then a `./` or `../` path is broken (past the vault's top too), another path with a `/` is from the vault's top (the absolute format), a bare name a title as `[[plan]]` (the shortest format). `.md` optional. The index records each link with its form (`notes::Form`: `[[…]]` or Markdown), so backlinks and `b` count both; `links` prints a broken Markdown link as `(path)`, its decoded escapes spelled out by the scrollback. A link to another file type (`pic.png`, a PDF, even a text note's `todo.txt`) is no note link (LK3: the viewer cannot know which a note is named after, and in Obsidian such files are attachments). Images naming a note count, as `![[embed]]` does. Tags are untouched. The viewer and `mv` do not know them yet (LK3, LK5), so `index_and_screen_agree` compares `[[links]]` until LK3. About 110 lines | Resolution tests (each form, relative, absolute, bare, `..` past the top, a heading, a file); `links` output |
| LK3 (done) | Viewer: a Markdown link naming a note (`md::notelink`, not another file type) is a page link marked Markdown, drawn as its text in the link style, its address hidden; n/N, Enter, a click and Backspace work as for `[[links]]`, resolved by `Notes::resolve_as` from the note's folder, a broken one saying why. `![text](note.md)` is a link too, as `![[embed]]` is. A link to another file type stays as before, its address dimmed. Never an OSC 8 target: the escape corpus is unchanged. `index_and_screen_agree` compares every link again, its notes built with Markdown links too. About 60 lines | Pager follow tests (Enter, click, Backspace, broken, a file); the property test |
| LK4 (done) | Live mode, clicks too, as the viewer: a Markdown link naming a note (and `![text](note.md)`) drawn as its text in the link style; `live::Link::markdown` and `Click::Link::markdown` mark it, its target the path where written; the app decodes it with `md::notelink` and resolves it by `Notes::resolve_as`, as the pager does. The cursor in it shows it as written. A path the parser decoded from an escape (`\\(`) is not found where written, so not clickable, as for web links. About 50 lines | `live_rows_are_the_viewers`; `live_markdown_links_are_note_links` |
| LK5 (done) | `mv` (and `new`) rewrite Markdown links as they rewrite `[[links]]`, by the same rule: every link that leads to one note now and would lead elsewhere, nowhere or to more than one after the move is written again (`find_path_as` sees the vault as the move leaves it, a link in the moved note from its new folder). Obsidian's help says only that it updates links on a rename; this rule also rewrites the moved note's own relative links that would break, as it keeps every link leading where it did. The new path (`new_path`): of a bare title, the path from the vault's top and one relative to the note's folder (`./`, `../`), the first that leads there, in the form written first (relative first for a relative link, the vault path first for one with a `/`, the bare title first for a bare one); `.md` kept if written and still leading there (else dropped: a `new` titled `plan.md` would capture `plan.md`, found by the property test, seed kept); a note whose name holds `#` cannot be linked, so its links stay. Percent-encoded (`encoded`): a blank as `%20`, as Obsidian writes it, and every character that would end or change the link (`%`, brackets, `#`, `?`, `\\`, `\|`, `^`, a backquote, a quote, controls). The fragment, the title, the `<…>` form and the link's text stay. Only a destination written as the parser read it is rewritten (no escapes), and a reference link's definition is not. About 150 lines | `relinked_rewrites_markdown_links`; `mv_and_new_keep_every_link_leading_where_it_did` with Markdown links in every form (20 000 cases) |
| LK6 (done) | Aliases: the `aliases` property (any case; a list as Obsidian's help writes it, or one value; an empty one none; the older `alias` key, which the help no longer names, not read), read by `md::props` into the index (`Notes::aliases`: the note, the alias, its name to show). The `[[` suggestions list each alias with the notes (`query::matches`: an alias past the notes' indexes), matched and sorted as a title, drawn `↪ alias` with the note's name dimmed after it, as Obsidian marks one; choosing it writes `[[Title\|alias]]` (the full name when the title is shared). Aliases resolve nothing and are not searched by `find`; Obsidian's unlinked mentions are not shown. About 100 lines | `aliases_are_suggested_and_written_as_shown_text` |
| LK7 (done) | Nested tags: `#a/b/c` (and a frontmatter `a/b/c`) counts for `#a/b` and `#a` too, any case, each shown as first written, so `ls #a` lists the notes tagged `#a` or below, as Obsidian's search finds `#a/b` by `tag:a`. Obsidian's tags view counts notes (its help); whether a parent's count holds its children's it does not say, so Crystal counts the notes with the tag or one below it, each once. `tags` lists them as a tree, sorted part by part (a child right after its parent, before a sibling such as `#a-x`), a child indented under its parent with its full name. At most 8 parents a tag, so a tag of a million `/`s is no million copies of itself. About 60 lines | `nested_tags_count_for_their_parents`; `tags` output |
| LK8 (done) | The guide (`view`, `edit`'s `[[` suggestions, `edit --live`, `mv`, `links`, `ls #TAG`, `tags`); decision 0080 points to 0082, and 0082 brought up to what was built (the path order, other file types, `mv`'s rule, nested counts). Docs only | `mdbook build` |
| LK9 (done) | Security review of LK1 to LK7. Found and fixed: `mv` found a Markdown link's destination by searching back for `](`, so a title holding `](plan.md` was rewritten instead of the destination, and one long link took quadratic time (now the destination is read where the parser ends the link's text, one pass); an alias holding `[[`, `]]` or `\|` would have ended the link it is written in (`[[Note\|a]]b]]`), so it is not offered; live mode's frontmatter looked up each line's list item by a scan (MD4), quadratic on a long list (11.6 s for 80 000 items, now 0.5 s). Checked and fine: decoding, path joining, `find_path`, `relinked`, nested tags (at most 8 parents) and aliases take time linear in the note (timed at 20 000 and 80 000 repetitions, `hostile_shapes_take_linear_time` extended); a note link never reaches an OSC 8 sequence (the viewer gives it no address, live mode marks it no web link; the escape corpus unchanged); a decoded control character is only ever looked up, and `links` prints it spelled out; `mv` rewrites only destinations (`mv_and_new_keep_every_link_leading_where_it_did`, 20 000 cases). Status: LK0 to LK9 done (2026-11-29) | Every check in CLAUDE.md |

## Steps MD0 to MD22 (GitHub and Obsidian Markdown, then beyond)

Asked by the user (2026-11-23): notes compatible with GitHub Flavored
Markdown and Obsidian Flavored Markdown, then beyond; the order below
agreed the same day. One rule for everything here: what Crystal adds
reads sensibly in Obsidian and on GitHub, so only syntax they already
know (callout types, frontmatter keys), never new marks. Each element is
drawn the same in the viewer and in live mode (`live_rows_are_the_viewers`
gets a case for each), but comments, which live mode shows dimmed as
Obsidian's live preview does (user, MD16). Status: MD0 to MD22 done
(2026-11-29). Declined: images in the terminal (image decoders
on hostile bytes), Mermaid (stays a code block), transclusion of
`![[note]]` (stays a link, 0034), two-dimensional math (fractions,
matrices), rendered HTML. Sizes are lines of code; tests come on top.
About 1 500 to 1 800 lines in all.

| Step | What | Check |
| --- | --- | --- |
| MD0 (done) | Decision 0080 written first, as the target: the syntax supported, the compatibility rule, the declined list; frontmatter `tags:` counted as tags; dependencies.md's renderer row. Docs only | `mdbook build` |
| MD1 (done) | One parser options constant, `md::OPTIONS`, used by `render`, `blocks`, `notes` (two places) and live mode; today `blocks` and `notes` lack strikethrough. About 10 lines | A property test: the links, tags and blocks found are the same with the indexer's and the renderer's parse |
| MD1b (done) | Four old disagreements MD1's test found, fixed (user, option A): `![[note]]` drawn and followed as a note link in the viewer and live mode, not `[image: note]`; a heading's text is one rule for the index, the viewer and live mode's jumps (`md::heading_text`): no link address (`# [x](rel)` was `x (rel)` on screen), inline HTML kept, a line break one space. About 50 lines | The saved seeds (`![[e]]`, `# <b>`, a two-line setext heading, a heading with a reference link) pass; the generator has embeds, HTML and `---` again; live mode's jumps in the same property |
| MD2 (done) | Frontmatter: `md::frontmatter` and `md::events`, which every reader of a note now parses through: a `---` line first in the note up to the next `---` line, given as a metadata block, the rest parsed on its own, as Obsidian does (pulldown-cmark's `ENABLE_YAML_STYLE_METADATA_BLOCKS` takes a `---` block anywhere, so a rule, text and a rule would become properties). Drawn as properties, keys dimmed and padded, list values comma-separated; a line Crystal cannot read stays as written, dimmed. `md::props`, a small reader for `key: value`, `[a, b]` and `- a` lists; no YAML crate. No `#tags` read in frontmatter. Live mode shows it as written until MD4. About 200 lines | Golden tests; `frontmatter.md` in the escape corpus stays inert |
| MD3 (done) | Frontmatter in the index: `tags` (and `tag`, any case) properties count as tags, as in Obsidian (each value split at commas and blanks, `#` dropped); a value that is exactly one `[[link]]` is a link (user, 2026-11-28): drawn and followed in the viewer, in backlinks and `links`, rewritten by `mv`. Nothing else in frontmatter is read (a YAML `# comment` is no tag). About 120 lines | Tag and link tests; `mv` rewrites a property link; the viewer draws the links the index has |
| MD4 (done) | Frontmatter in live mode, the same rows: `md::props::rows` says how each line is drawn, for the viewer and live mode alike. Keys dimmed, `: ` drawn as the padding to the values' column (`Show::Pad`), quotes, brackets and an item's `- ` hidden, a `[[link]]` value a link a click follows; a `- a` list's items one per row under the values (in the viewer too: live mode cannot join lines); blank lines kept. Each line is an element, shown as written with the cursor on it; the fences have no row, shown while the cursor is in the frontmatter. The guide. About 250 lines | `live_properties_are_the_viewers`, `frontmatter_is_drawn_as_properties` (live) |
| MD5 (done) | Footnotes `[^1]`: `ENABLE_FOOTNOTES` (in `md::OPTIONS`, so the index reads definitions' links and tags too); numbers in `md::footnotes` (labels ignoring case, as the parser; a definition no reference names numbered after the rest, dimmed, no link). Enter, n/N and a click work on footnote numbers; Backspace returns. A reference drawn as a superscript number (`¹`, numbered by first reference, as on GitHub), clickable to its definition; a definition drawn where it is written, its number clickable back (moving definitions to the end, as Obsidian's reading view does, could not match live mode, which draws in place). An undefined `[^x]` stays as written. About 150 lines | Golden tests; jump tests in the pager |
| MD6 (done) | Inline footnotes `^[text]` (Obsidian; pulldown-cmark has none): a superscript number, the text dimmed in place, `¹(text)`. Found by `md::footnotes::Numbers` over the parser's events: a `^` as written ending a text event right before a `[` as written, up to its `]` with the brackets between balanced, in the same element (not across emphasis or blocks, not escaped, never in code; `^[[w]]` and `^[l](u)` stay links); numbered with the references in the order written, as Obsidian does. About 60 lines | Golden tests; not inside code |
| MD7 (done) | Footnotes in live mode, clicks too; the guide. `Show::Sup` draws a number over `[^1]`, a definition's `[^1]:` and an inline footnote's `^`, `Show::Fixed` its `(` and `)`; a definition hangs as a list item does (`layout::Container::Note`); each is an element. A click on a number moves the cursor (`Click::Jump`) to the definition's text or the first reference. A paragraph's later lines now hide their leading blanks (and `>`s in a quote), as the viewer strips them: a definition's `    more` lined up. About 250 lines | `live_rows_are_the_viewers`; click tests |
| MD8 (done) | Callouts (`md::callout`, read from the quote's first line in the source, for the viewer and, in MD10, live mode; the colors are the terminal's own or the two fixed ones `ui::frame` turns for light themes, 215 and 61; a fold sign is read and left out until MD9): a quote whose first line is `> [!type] Title` (GitHub's five alerts are the same syntax). Obsidian's types and aliases, case-insensitive, each with a label and a color from both palettes (0079); an unknown type looks like `note`; no title means the type's label. Bar and title in the callout's color, title bold; nested callouts through nested quotes. About 150 lines | Golden tests for every type, light and dark |
| MD9 (done) | Callout folding: `-` folded at first, `+` open, toggled by a click on the title or Tab (the viewer has no cursor, so Enter stays the link key, as for headings), with the heading fold's code: a foldable callout is a page section of level 0, its end its own. About 50 lines | Pager fold tests |
| MD10 (done) | Callouts in live mode, folding too; the guide. The layout's quote bar takes the callout's color and records foldable callouts (`Layout::callouts`), which `fold::section` folds as it folds headings; `-` ones folded on the first frame. The marker and the blanks after it are an element, hidden, or a known type's label in its place (`Show::Fixed`); the title's line in the title style. An unknown type with no title shows its name as written, in the viewer too (no copy of note text to capitalize). About 200 lines | `live_rows_are_the_viewers`; fold tests |
| MD11 (done) | `> [!secret]` (Enter shows it after n selects its line, the viewer having no cursor; leaving the note clears what was shown, Ctrl+E and lock drop the pager; the viewer leaves out every event reaching past the body's start, by source range, so a Setext title or inline code running on cannot draw it; live mode covers the first body line with one fixed run in the title line's prefix and folds the rest, drops links there and boxes no table there; `search` prints one `[secret]` a callout, so how many lines match does not show): its body drawn as one fixed `•••••••• (click to show)` line (the same for any length, so the length does not show), shown on a click or Enter, hidden again on leaving the note, Ctrl+E and lock. In live mode it is shown only while the cursor is inside, as any line being edited. `search` and the shell show a hit inside it as `[secret]`. A plain callout in Obsidian and on GitHub. About 120 lines | Tests that no grapheme of the body reaches the grid until shown, nor `search`'s output |
| MD12 (done) | Decision 0081: what `[!secret]` protects (a look over the shoulder, a screen share, a screenshot) and what not (it is in memory and the vault as any note text, the editor shows it, and the index reads it: tags, links, headings and block ids in it show in `tags`, `links`, the `[[` popup and backlinks, stated plainly, user 2026-11-29); threat model A8 (shoulder surfing); the guide's view, edit --live and search rows link 0081 | `mdbook build` |
| MD13 (done) | Highlight `==text==` (Obsidian; pulldown-cmark has none): `md::highlight::marks`, a run of exactly two `=` as written in a text event (not escaped, never in code, frontmatter, an autolink or a `[[link]]`'s target); one not followed by a blank opens, one not preceded by a blank closes the nearest open one in the same element and on the same line, so `==a *b* c==` works across emphasis and no pair reaches from a callout's title into a `[!secret]`'s body; an unmatched `==` stays as written. The viewer leaves the marks out, the text between on olive 58, light orange 222 in light themes (`ui::frame`). About 150 lines with tests | Golden and property tests (pairs never cross a block or code) |
| MD14 (done) | Highlight in live mode, the guide: the marks hidden, each pair an element the cursor reveals, the text between on the viewer's background, with `md::highlight::marks` (an inline footnote now an element there, so no pair crosses its brackets). About 60 lines | `live_rows_are_the_viewers` |
| MD15 (done) | Comments `%%…%%`, inline and across lines and blocks (`md::comment`): a `%%` written as is in a text event, never in code, the frontmatter or a `[!secret]` body (so a secret's text changes nothing shown outside it), not escaped; each two `%` of a run one delimiter (`%%%%` empty); they open and close in turn, one left open runs to the note's end, as in Obsidian. The viewer leaves out every event wholly inside one (a tag with its contents; a table's rows and cells go with the table) and hides the commented part of written text, a highlight's or inline footnote's style still ending. As in Obsidian (its 0.10.12 changelog), links and tags in comments stay indexed (backlinks, `mv`); headings and `^ids` wholly in one leave the index and `md::blocks`, since nothing can jump to them (user, 2026-11-29). About 210 lines with tests (user agreed) | Golden tests; a comment inside code stays code |
| MD16 (done) | Comments in live mode, drawn as Obsidian's live preview does (checked: it shows them grayed, `%%` included, and hides them only in reading view; the user chose its look over the viewer's rows, 2026-11-29): every byte in one as written and dimmed, its elements, code, links, fences, folds and tables dropped, its lines without line markup, a heading in one opening no section; a `[!secret]` in one stays covered. The guide. About 90 lines with tests | `live_rows_are_the_viewers` |
| MD17 (done) | Bare links (GitHub): `md::bare`, `https://`, `http://` and `www.` (any case) in written text outside code, frontmatter, links and comments, where GitHub starts them (a line's start, a blank, `*_~(`), with a valid domain (two parts or more, no `_` in the last two), up to a blank or `<`, then GitHub's trailing punctuation, `)` and `&entity;` rules; `www.` opens as `https://`. Kept only if `link::clickable` takes the target (A3), so a link with a non-ASCII byte (`ä`, or a hostile byte the sanitizer spells out) is text; a `==` inside one is no highlight mark. The viewer draws them as links, Ctrl+click opens them. About 110 lines and 80 of tests | Tests from GitHub's spec examples; the escape corpus |
| MD18 (done) | Bare links in live mode, clicks too; the guide: `md::bare` again, each link drawn as the viewer draws it, an element (the cursor in it shows it for editing) and a web link a Ctrl+click opens; `live::Link::www` gives a `www.` one's cells `https://` before the address. About 60 lines | `live_rows_are_the_viewers` |
| MD19 (done) | Math, first tier: `ENABLE_MATH` in `md::OPTIONS`, so `_` and `*` inside `$…$` and `$$…$$` are no longer emphasis (nor links or tags, for the index too; `md::heading_text` takes the TeX); TeX drawn as written in the code style, without its `$`s, as inline code (pulldown-cmark gives `$$` as an inline event: no box, user 2026-11-29); a `$$` alone on its line (`md::math_fence`) takes no row in the viewer and is a fence in live mode, shown while the cursor is in the math. Live mode lays out inline code and math over several lines as a paragraph's (their later lines' blanks markup), which also fixed multi-line inline code in a tight list item. About 70 lines and 60 of tests | Golden tests (`$a_1 + b_1$` keeps its underscores) |
| MD20 (done) | Math, second tier: `md::tex`, 202 commands to Unicode (Greek letters, operators, relations, arrows, sets, `\sum`, `\int`, `\infty`; `\left`, `\right` and sizes hidden), `^` and `_` with one character or a braced group as superscript and subscript where Unicode has every character; anything else stays TeX as written. Shared by the viewer and live mode as pieces of the note's own text (as written, hidden, or a fixed symbol from the tables), so no note text is copied; a later line's blanks and `>`s hidden. Found on the way: a `==` pair could cross a line through a code span running over it; an event over a line now ends the open marks (seed kept in `proptest-regressions/md/highlight.txt`). About 250 lines of tables and code, 70 of tests | Table tests; a property test that unknown input comes out unchanged |
| MD21 (done) | Task toggle: in the editor (live mode and plain), a click on a task's `[ ]` or `[x]` toggles exactly that marker's one byte as an undoable edit of its own, saved as any edit, the cursor kept; nothing changes unless the parser marks those three bytes as a task (`md::task_box`), and not in a comment, nor under a hidden `[!secret]`'s fixed line (`Look::covers`). The view reports `Click::Task`, `Editor::toggle_task` edits. The viewer stays read-only. The guide. About 60 lines and 60 of tests | Editor tests; undo restores the text |
| MD22 (done) | Security review of MD0 to MD21 (parser paths on hostile text, the secret callout, bare links, the task toggle); decision 0080 brought up to what was built; status. Found and fixed: quadratic time on hostile notes, which would hang Crystal with the vault open (auto-lock cannot fire): a bare link's domain and path scans and its `)` count (domain capped at 253 bytes, a candidate skipped whole), open highlight marks dropped by rescans, a scan of every bare link per mark and of every secret per comment delimiter and per `search` hit, `md::callout` reading each nested quote's line to its end, live mode reading the first line (`frontmatter`) once per event, and live mode's look scanning every secret and fold per row, run and link (merged ranges, one search each; a fold shared by a callout and a secret keeps the longer); `hostile_shapes_take_linear_time` guards them. A footnote in a secret's body took a number, and an inline footnote from a secret's title into its body was drawn, both telling what the body holds: neither counts now (0081). Live mode draws math not delimited by `$`s as written. Checked and fine: no note text copied outside `Zeroizing`, no Debug on text, every TeX symbol safe on screen (a test), math ranges always delimited (a one-off property check), `y` never copies a secret's line, a task under a secret's fixed line never toggles | Every check in CLAUDE.md |

## Steps LL1 to LL3 (Landlock ABI 10; done)

Asked by the user (2026-11-20) when `landlock` 0.4.8 brought ABI 10:
use the crate's new features as far as they help. Decision 0077.

| Step | What | Check |
| --- | --- | --- |
| LL1 (done) | `landlock` =0.4.8 (diff from 0.4.7 read: new `unsafe` only in a musl-only `PathFd` fix and tests, no new crate); ABI 10 required, so `BIND_UDP` and `CONNECT_SEND_UDP` are handled with no rule and always denied. Quiet controls never used (every denial logged). About 6 lines | fmt, clippy, test, deny, audit; the refusal test names ABI 10 |
| LL2 (done) | Sandbox check `landlock-udp`: a UDP bind under Landlock alone gives `EACCES` (a connect or send binds first, so this covers all of UDP). About 10 lines | Mutation-checked: with the ruleset at ABI 9 the bind was `ALLOWED` and the test failed |
| LL3 (done) | Decision 0077; 0010 cut to the hard requirement, 0060 and 0070 brought up to date; Sandboxing (5.1, 5.2, 5.4, 9), Startup, Dependencies, Syscalls, Testing, the threat model, the setup guide (Linux 7.2 or newer) | `mdbook build` |

Future work, not started:

| What | Why | Gain |
| --- | --- | --- |
| Landlock ABI 11 (Linux 7.3): restrict with `LANDLOCK_RESTRICT_SELF_NO_NEW_PRIVS`, once `landlock` supports it (a raw syscall would need `unsafe`) | no_new_privs set by the same call that enforces the ruleset, only if it succeeds; Landlock used to the fullest (user, 2026-11-20) | Small: `prctl` already sets no_new_privs before the sandbox, and seccomp needs it there; `prctl` stays |

## Steps BL1 to BL2 (live mode: blank lines as written)

Reported by the user (2026-11-20) with screenshots: Enter on a blank
line added a line that did not show. Live mode hid a blank line after
another (step LV1, the viewer's rule) unless the cursor was on it, so
each new blank line hid once the cursor moved on to the next one.
Option A, as in Obsidian's live preview: every blank line gets a row.

| Step | What | Check |
| --- | --- | --- |
| BL1 (done) | Live mode draws every blank line (before the first block, in a row, after the last, the empty line after a final line break); only fences and Setext underlines stay hidden. The viewer's added blank rows (step LV2) stay | Unit tests: a run of blank lines shows whole with the cursor elsewhere; Enter on a blank line adds a row |
| BL2 (done) | Decision 0045 and the setup guide; fmt, clippy, test, deny, audit, mdbook | Review: no note text in strings |

## Steps TD1 to TD4 (live tables: three fixes from use)

Reported by the user (2026-11-20) with screenshots:

1. Backspace in a row whose cells are all empty should delete the row,
   as in Obsidian; it deleted the space or pipe before the cursor.
2. Dragging a selection over a table made it flicker between the box and
   the text as written: a selection reaching out of a table drew it as
   written (TB1's rule), which has other rows (no borders), so the same
   mouse row then landed on other text, back inside, boxed again.
3. A click on a border row between two rows put the cursor on the next
   line's start, its hidden `|`, which drew the table as written.

| Step | What | Check |
| --- | --- | --- |
| TD1 (done) | Backspace in a body row of empty cells (the header never) deletes the row and its line break, the cursor to the end of the row above's last cell; one undo step | Unit tests: a last row, a middle row, the first body row (the cursor to the header), a row with text kept, a header of empty cells kept, not live |
| TD2 (done) | Clicks and drags in a table land in a cell (`in_cell`, as the keys do): never on a hidden pipe, the padding or the `\|---\|` line. Found by the cursor property test: Tab from the padding past the last cell stayed there; it now goes to the nearest cell | Unit tests: a click on a pipe or the `\|---\|` line lands in the nearest cell; a drag likewise |
| TD3 (done) | A selection reaching out of a table keeps it boxed, its cells' selected text highlighted: only the cursor on a hidden pipe or padding (now only by undo or an edit) draws it as written | Unit tests: a selection from above into a cell, from a cell to below, over the whole table: boxed; the cursor property test |
| TD4 (done) | Decision 0045 and the setup guide; fmt, clippy, test, deny, audit, mdbook | Review: positions snapped, no note text in strings |

## Steps TC1 to TC3 (live editing: Tab fills a row and adds one, as in Obsidian)

Asked for by the user (2026-11-20) after a complexity warning (about 65
lines of code and 60 of tests, no security benefit): Tab in a live
table now edits the text where TB4 did nothing, as Obsidian does. In a
short row's last cell (a row written with fewer cells than the header,
whose missing cells the box draws empty but hold no position), Tab adds
the missing cells, `  |` each, after its closing `|` (or the `|` it
lacks), and goes to the first of them. In the last row's last cell, Tab
adds a row after the table, `  |` per column after the last line's own
leading markup (a quote's `> `, a list's indent), and goes to its first
cell. Each is one undo step. Shift+Tab is unchanged; Tab from a pipe or
padding past the last cell still does nothing. Written in Obsidian's
style (the user's choice over re-padding the whole table): an empty
cell's cursor sits after its first space, so typing into `|  |` reads
`| x |`, in hand-written empty cells too. No new decision: 0045 is
updated in place.

| Step | What | Check |
| --- | --- | --- |
| TC1 (done) | `Cells::tab` returns `Tab::To` (a move) or `Tab::Add` (text to insert, where, and the cursor after); `Cells` keeps the column count and each row's line end; the new row copies the last line's leading `>`s, spaces and tabs | Unit tests: a short row with and without its closing pipe, the last cell of a full last row, a header-only table, a table in a quote; the edited text's cells found again with the cursor in the new cell |
| TC2 (done) | The editor applies `Tab::Add` as one undo step (a full note cannot get there: live mode ends at 1 MiB); empty cells hold the cursor after their first space (`layout::trimmed`); the live property test checks the cursor in a cell after Tab in a table too | Unit tests: Tab, typing `\| q \| r \|`, undo restores the table, a short row filled then a row added; the property test with 5000 cases |
| TC3 | Merged into TP4 (one update of 0045 and the guide for both) | |

## Steps TP1 to TP4 (live editing: re-padding a table's Markdown, as in Obsidian)

Asked for by the user (2026-11-20) after a complexity warning (about 140
lines of code and 115 of tests, no security benefit; "a non usable
secure app means nothing"): a live table's Markdown is re-padded so its
pipes line up in the source too, as the Advanced Tables plugin does in
Obsidian. When: on Tab in a table (its move, filled row or new row and
the padding are one undo step), and when a move (arrows, Home, End,
PgUp, PgDn, a click, the wheel) takes the cursor out of a table, without a
selection (its own undo step: Ctrl+Z after leaving takes the padding
back first; undo itself never pads, so it can always go further back).
Never while typing: text right of the cursor does not move.

The padding: each line as `lead| cell | cell |`, its own leading markup
kept (a quote's `> `, a list's marker or indent), each column as wide as
its widest cell as written (at least 3), cells padded by their column's
alignment (right-aligned on the left, centered on both sides), the
`|---|` line as dashes of that width with the alignment's colons, a short
row's missing cells added empty, trailing spaces in a cell dropped.

Rewriting text the user did not type must never change a note's
content, so the padding refuses (leaves the table as written) rather than
guess: a table not `measurable` (a tab or a spelled-out character in a
cell), a row with anything outside its cells but pipes, spaces and tabs
(extra cells past the header's, which the parser ignores, so their text
would be lost), a row of no cells; and after padding, the edited text is
parsed again and every cell's text must come out the same, in the same
order, or nothing is written. Built in a `Zeroizing` string: it holds
note text. A table already padded is left alone (no empty undo step,
the note not marked changed).

| Step | What | Check |
| --- | --- | --- |
| TP1 (done) | `editor/repad.rs`, pure: `repad(text, at)` gives the table's range, its padded text and a position map (a cell's offset kept, after the table shifted), or `None` (refused or already padded) | Unit tests: columns lined up, alignments, wide characters, escaped `\|`, a quote and a list, missing cells, CRLF, refusals (extra cells, a tab), already padded |
| TP2 (done, with TP1: alone it is dead code) | Tab pads, in the same undo step as its move or added cells, the cursor mapped | Unit tests: Tab pads; one Ctrl+Z restores the table as written |
| TP3 (done) | Leaving a table by a move, a click or the wheel pads it, its own undo step, the goal column kept (`table_here` before the move, `pad_left` after); two earlier motion tests start from padded tables | Unit tests: arrows and a click out pad; moves inside, Shift+arrows, a click inside and undo do not |
| TP4 (done) | A property test: padding keeps every cell's text and is idempotent, the cursor in its cell; decision 0045 and the setup guide (Tab, the new row, the padding); fmt, clippy, test, deny, audit, mdbook | Review: no note text outside `Zeroizing` strings, refusals cover every lossy case, no `unsafe`, syscalls or dependencies |

## Steps TB1 to TB6 (live editing: typing inside a boxed table)

Asked for by the user (2026-11-20) after a complexity warning (option B,
the highest-risk one; estimated then at 400 to 600 lines): in live mode
a table stays boxed while the cursor or the selection is in it, as in
Obsidian, and the cursor moves through its cells. Answers given before
this roadmap:

- Tab goes to the next cell, from a row's last cell to the next row's
  first; Shift+Tab to the previous cell, from a row's first cell to the
  row above's last. Tab in the last cell of the last row and Shift+Tab
  in the first cell do nothing: they never add a row or a tab character
  to a table. Outside a table, and in the plain editor, Tab types a tab
  as now and Shift+Tab does nothing.
- Only cell text holds the cursor: the hidden pipes and the padding
  around the text never do. Right at a cell's end goes to the next
  cell's start, Left at its start to the previous cell's end; past the
  table's first or last cell they leave the table as now. Typing `|`
  splits a cell as written Markdown does; the box is redrawn from the
  text on the next frame. As a consequence of that rule, Home and End go
  to the cell's start and end inside a table (the line's start is a
  hidden pipe). The `|---|` line and a short row's missing cells hold no
  cursor position: every move skips them.
- A cell that wraps onto further rows holds the cursor on every one of
  them: each grapheme keeps the row and column it is drawn at, so the
  cursor, the selection and clicks land there.
- Up and Down go to the same column's cell in the row above or below,
  keeping the offset in the cell in graphemes (clamped to its length);
  above the first row or below the last they leave the table as now.
  Not done: moving between a wrapped cell's rows first. The editor moves
  by line everywhere (a wrapped paragraph's rows too), since it does not
  know the screen's width; that would make tables the one place where it
  needs it (about 80 lines more, the view's wrapping given to the
  editor). Up and Down go by table row instead.

How it stays safe and simple: the editor finds the cells itself, on a
key, from the same parse the view draws from (`live::parse`, its
`Layout::tables`), only when live and when the cursor's line holds a
`|`; nothing about tables is kept in step with edits. Every position it
moves to is a cell's text start, end, or a grapheme boundary inside it,
and still goes through `snap`. The element under the cursor inside a
cell is drawn as written, as anywhere in live mode, so its column widens
while it is edited (its written width counts in the column's fit); a box
that no longer fits the screen is drawn as written, as now. A selection
reaching outside the table draws the table as written, as now. No
security benefit; about 450 lines of code and 300 of tests. No new
decision: 0045 is updated in place, as for LT and LW.

| Step | What | Check |
| --- | --- | --- |
| TB1 (done) | The view: a boxed table no longer unboxes for the cursor or a selection inside it; its lines and wrapped rows hold positions (the row walk, `position_at`, `line_row`, scrolling to a cursor on a wrapped cell row); `draw_boxed` draws the cursor and the selection; revealed markup counts at its written width in its column's fit. Found by the property test: a short row's missing cells, which the parser places past the line, hold no position; a table whose cells hold a tab or a character spelled out (drawn wider than measured, so it spilled over its column even before TB1) is drawn as written. About 210 lines | Unit tests: the cursor drawn in each cell, on a wrapped row, at an empty cell; scrolling to it; a click per row; the cursor property test with tables (drawn once, never on a pipe or padding) |
| TB2 (done) | `editor/cells.rs`: the cells around the cursor, pure, from `live::parse` (none unless live and the line holds a `|`): the cell the cursor is in, the next and previous cells, the cell above and below; the editor learns it is live (`set_live`, as `set_note`). About 110 lines | Unit tests: cells of a header row, a body row, a short row, escaped `\|`, a table in a quote and a list, a `|` outside a table, not live |
| TB3 (done) | Left, Right, Home, End in a table, with and without Shift (the selection grows across cells). About 60 lines | Unit tests per key at each cell edge and at the table's edges; selection across cells |
| TB4 (done) | Tab and Shift+Tab: next and previous cell, row to row, nothing at the ends; Tab in the suggestion list still links. About 40 lines | Unit tests: every cell in order and back, the ends, outside a table, the plain editor, an open suggestion list |
| TB5 (done) | Up and Down (with Shift): the same column's cell in the row above or below (a short row's last cell when it has no such column), the offset kept, leaving the table at its ends with the cell offset as the goal column; a move by line or page landing on a hidden pipe goes on to the nearest cell. Found while testing: the layout now leaves a short row's missing cells out (the parser's empty cells at the row's end), so TB1's and TB2's guards for them went. About 90 lines | Unit tests: across rows of different cell lengths, short rows, the `|---|` line skipped, leaving above and below |
| TB6 (done) | A property test: any table, any keys, live: the cursor is never on a hidden pipe or padding of a boxed table, and is drawn once; decision 0045 and the setup guide; fmt, clippy, test, deny, audit, mdbook; the live property tests with `PROPTEST_CASES=5000`. Found by it: PgDn onto a last `|---|` line, Home/End from outside a cell (one rule, `in_cell`, now ends every move), and a space typed at a cell's end unboxing the table (the cursor now counts as in the cell up to the spaces after its text, the column widening to hold it) | Review of the diff: positions always snapped, no note text in strings, no `unsafe`, syscalls or dependencies |

## Steps RF1 to RF8 (refactor the editor's code before B; done)

Asked for by the user (2026-11-20) before option B (editing inside a
boxed table, as in Obsidian; its own roadmap follows): split the
editor's code so each file does one job, with comments saying why each
block exists, so peers can audit it. No behaviour changes: every test
passes unchanged in every step (tests move with their code), the live
property tests run with `PROPTEST_CASES=5000`, and each moved function
is checked to be the same code (only paths and visibility change). New
code is limited to module headers, why-comments, and two patterns that
make invariants visible in types: a `RowStart` newtype in place of the
bit arithmetic on row starts, and one row iterator in place of the five
hand-written row walks. Later, separately if wanted: `md/render.rs`,
`term.rs`, `session.rs`, `pager.rs`, `commands.rs`.

`src/editor/view.rs` (about 1 800 lines of code and 1 750 of tests)
becomes a directory of single-job modules under `src/editor/view/`:

| Step | What | Check |
| --- | --- | --- |
| RF1 (done) | `view/glyph.rs`: how one grapheme is measured and drawn (shapes, escapes for invisible characters, tab stops, `put_grapheme`) | Tests unchanged; moved code identical |
| RF2 (done) | `view/rows.rs`: the row walk: `RowStart` (a line's row, or a drawn row before a line and its ordinal), `Row`, `row_at`, `row_start`, `top_for`, a `Rows` iterator used by drawing, scrolling, clicks and `line_row` | Tests unchanged; the cursor and scroll property tests with 5000 cases |
| RF3 (done) | `view/look.rs`: live mode's look of one frame (`Live`, renamed `Look`): what is revealed, hidden, skipped; `Look::new` split into named steps (reveal, folds, skipped lines, blank rows, tables), each a function | Tests unchanged; 5000 cases |
| RF4 (done) | `view/fold.rs` (folds kept by offset, moved by changes) and `view/table.rs` (boxed tables: fitting, wrapping, borders, drawing, clicks) | Tests unchanged |
| RF5 (done) | `view/suggestions.rs`: the link suggestion list under the cursor and its mouse mapping; `view.rs` keeps `View` (state, `draw`, scrolling, the mouse) | Tests unchanged |
| RF6 (done) | `editor.rs`: `editor/motion.rs` (cursor moves, words, lines, selection) and `editor/brackets.rs` (closing pairs) apart from the key dispatch | Tests unchanged |
| RF7 (done) | `editor/suggest.rs`: `suggest/query.rs` (what is typed after `[[`, pure matching), `suggest/ids.rs` (new `^id`s and the block request), the list and its keys staying in `suggest.rs` | Tests unchanged |
| RF8 (done) | The architecture chapter's module map; every module's header says its one job and its invariants; fmt, clippy, test, deny, audit, mdbook | Review: no logic changed (diff of moved bodies), no new `unsafe`, syscalls or dependencies |

## Steps LW1 to LW4 (live editing: wide tables as in the viewer; done)

Asked for by the user (2026-11-20) after a complexity warning (option B
of three; the viewer's unboxed fallback and leaving it as written were
declined): a table too wide for the screen looks as in the viewer while
the cursor is not in it, its columns narrowed by the viewer's
`fit_columns` and each cell wrapped inside its column by the viewer's
`wrap_each`, a row as tall as its tallest cell. Those extra rows show
text from several cells side by side, so they cannot be ranges of the
note like other rows. They are drawn rows like the border rows: no
position, since the cursor is never in a boxed table (it unboxes the
table). Every boxed row is drawn whole from its cells (LT3's per-byte
cell borders go), so fitting and wide tables take one path. A table
whose columns would keep fewer than 3 columns stays as written (the
viewer unboxes it). No security benefit; estimated at about 200 lines
of code net and 150 of tests, done in about 160 net (LT3's per-byte
cells removed) and 65 of tests.

| Step | What | Check |
| --- | --- | --- |
| LW1 (done) | Drawn rows by list: the 2-bit row marks become one ordered list of drawn rows before each line (a blank row, a border, later a table row's continuation), a row start's top bit and an ordinal saying which. A refactor: rows drawn as now. About 40 lines changed | All tests unchanged; the cursor property test with `PROPTEST_CASES=5000` |
| LW2 (done) | Table rows drawn whole: a boxed line is one row, not wrapped, drawn from its cells' ranges, padded by alignment (its `|---|` line as `├─┼─┤`); LT3's `Show::Cell`, hidden runs, prefixes and suffixes go. A click lands at the clicked cell's text. Same look as now | LT tests unchanged but the click; a click per column |
| LW3 (done) | Wide tables: column widths by `fit_columns` (made public in `md::render`), cells wrapped by `wrap_each` over their drawn text, trailing spaces dropped; continuation rows before the next line, ahead of its border | Unit tests: a wide table's rows, a tall cell in the last row, scrolling over continuation rows; the cursor property test |
| LW4 (done) | The comparison with the viewer for a wide table is LW3's `live_wide_tables_wrap_cells_as_the_viewer` (at a real terminal's widths; `live_rows_are_the_viewers` draws live mode a column wider to line up paragraphs, so a table fits differently there); decision 0045 and the setup guide; fmt, clippy, test, deny, audit, mdbook; live property tests with `PROPTEST_CASES=5000` | Review of the diff: row starts, note text, `unsafe`, syscalls, dependencies |

## Steps LT1 to LT4 (live editing: boxed tables; done)

Asked for by the user (2026-11-20) after a complexity warning: a table
the cursor and the selection are not in looks as in the viewer: a
`┌─┬─┐` row above it, `│` cells padded and aligned, `├─┼─┤` for the
`|---|` line and, as the viewer draws it, between every two body rows,
a `└─┴─┘` row below it; cells styled (bold, links, `code`) with their
markup hidden. With the cursor or the selection in it, the table is
drawn as written (indented, cells still styled, the element under the
cursor as written), so column widths never move while typing. A table
whose box does not fit the screen is drawn as written too (the viewer
wraps its cells instead). The border rows are rows the note does not
have: the viewer's added blank row (`GAP`, step LV2) becomes one of
three row marks before a line, in this order: a table's bottom border,
the blank row, a table's top or inner border. No security benefit;
estimated at about 250 lines of code and 180 of tests, done in about
370 and 255. Rules as for LV1 to LV3.

| Step | What | Check |
| --- | --- | --- |
| LT1 (done) | Parsing: a table is no longer drawn raw (cells styled, their markup elements the cursor reveals); the layout records each table: its lines, alignments, each row's line and cells (trimmed), and each column's width as drawn (from the runs). About 70 lines | Unit tests: cell ranges and widths with hidden markup, a table in a quote and in a list, short rows; the existing property tests |
| LT2 (done) | Row marks: `GAP` becomes a 2-bit mark (bottom border, blank row, top or inner border); every reader of a row start strips the mark; a table not edited and fitting the screen is boxed, its border rows drawn from fixed pieces (`QUOTE_BAR` dashes), skipped in folds; a click on one goes to the line below. About 100 lines | Unit tests: rows of a boxed table at the text's start and end, after a heading, before a blank line; scrolling over border rows; the cursor entering unboxes |
| LT3 (done) | Boxed lines: the prefix gains `│ ` and the first cell's padding, the bytes between two cells draw as ` │ ` with both paddings, the rest of the line as padding and ` │`, the `|---|` line as `├─┼─┤`, all fixed strings; a click on padding lands on the cell's nearest character. About 80 lines | Unit tests on the drawn grid: alignment, wide characters, styled cells, a short row; the cursor property test with tables |
| LT4 (done) | The comparison test gains tables (`live_rows_are_the_viewers`); decision 0045 and the setup guide; fmt, clippy, test, deny, audit, mdbook; the live property tests once with `PROPTEST_CASES=5000` | Review of the diff: every row start reader strips the mark; no note text in strings, no `unsafe`, syscalls or dependencies |

## Steps LV1 to LV3 (live editing: the viewer's rows; done)

Asked for by the user (2026-11-20) after comparing screenshots, with a
complexity warning: live mode's rows match the viewer's while not
edited. The viewer gives no row to a code block's fences or a Setext
underline, merges blank lines into one between two blocks, drops them
before the first block and after the last, and adds one between two
blocks the note does not separate. No security benefit; about 210 lines
of code and 150 of tests.

| Step | What | Check |
| --- | --- | --- |
| LV1 (done) | Lines without a row: the layout marks fences and Setext underlines; the view skips them and extra blank lines like folded ones, unless the cursor or the selection is on them or a revealed element covers them (the cursor in a code block shows its fences). About 60 lines | Unit tests: each kind skipped, shown again under the cursor; the cursor property test with fences, blank runs and underlines |
| LV2 (done) | The viewer's added blank row: a row with no text before a block the note does not separate from the one above (a heading, a paragraph after a list, a list after a paragraph), counted by the row walk, scrolling and the mouse (a click there goes to the line below). About 150 lines | Unit tests on rows, scrolling and clicks; the property test |
| LV3 (done) | The comparison test checks rows as well as columns (`live_rows_are_the_viewers`, a note shaped like a real one; checked once that it fails without LV1 or LV2); decision 0045 and the setup guide; fmt, clippy, test, deny, audit, mdbook | Review of the diff: every reader of a row start strips or checks the gap mark; no note text in strings, no `unsafe`, syscalls or dependencies |

## Steps LF1 to LF4 (live editing: folding and links as in the viewer; done)

Asked for by the user (2026-11-20) after a complexity warning: in live
mode, whatever is not being edited works as in the viewer. Headings
fold: the viewer's marker shows in the gutter under the mouse (bold
orange `v` open, `>` folded), a click on it folds or unfolds the
section, a folded heading ends in ` …`. A click on an internal link
(not drawn as written) follows it: its note opens live, at its heading
or block; with unsaved changes Crystal says to save first, as Ctrl+E
does. Web links are the terminal's (Ctrl+click), their address hidden
(decision 0054). What cannot work as in the viewer, since keys type
text in the editor: Tab, n/N, Enter, Backspace (back), y and Y; and a
click on a heading's text places the cursor, so only the marker folds.
A fold opens when the cursor or the selection enters its section (Up,
Down, a paste, undo), so the cursor is never hidden. No security
benefit; about 330 lines of code and 300 of tests. Rules as for LE1 to
LE7; motion reports in the editor follow decision 0076's rule (they
never count as activity).

| Step | What | Check |
| --- | --- | --- |
| LF1 (done) | Folds: the buffer records each change's offsets (never text) for the view; the layout lists headings outside quotes and lists; the view keeps folded headings by offset, moved with each change, dropped when their heading goes, opened when the cursor or selection enters; the row walk skips a folded section, its heading ends in a dimmed ` …`. About 120 lines | Unit tests: fold and unfold, edits above and inside move or drop the fold, the cursor entering opens it, scrolling past a fold; the cursor property test with folds |
| LF2 (done) | Markers: motion reports on in the live editor (buttons only in the plain one, as now), the marker on the hovered heading's gutter cell, a click on it folds or unfolds. About 70 lines | Unit tests: hover, click, clicks elsewhere place the cursor as before |
| LF3 (done) | Links: `live::parse` records each link's element and whether it is internal; a click on a link not drawn as written follows it (internal: its note live at its heading or block, unsaved changes: save first; web: Ctrl+click it); web links carry the terminal's hyperlink as in the viewer. About 140 lines | Unit tests: which clicks follow; a binary test: a click follows a `[[note#heading]]`, motion reports off after leaving the editor |
| LF4 (done) | Decisions 0045 and 0076 updated in place (motion reports in the live editor), setup guide, `scripts/check-mouse.sh` items, fmt, clippy, test, deny, audit, mdbook | Review of the diff for mode sequences left on, the activity rule, note text in strings, `unsafe`, syscalls, dependencies |

## Steps LR1 and LI1 to LI3 (live editing: reveal by word, viewer indentation; done)

Asked for by the user (2026-11-19) after trying `edit --live`, with a
complexity warning: (LR) only the element the cursor is in or beside is
drawn as written (`**bold text**`, a link, inline code; a heading while
the cursor is on its line, a code block's fences while it is inside,
a list marker or a quote's `>` when the cursor touches it); a space
typed after `**bold text**` styles it again; a selection reveals every
element it touches. (LI, "full match") lines are indented as in the
viewer: 2 columns per heading level for a section, `│ ` per quote,
list items at the viewer's widths with wrapped rows hanging under
their text, code blocks as a gray box padded to their widest line;
the line's own leading markup (spaces, `>`, `-`, `#`) is hidden while
the viewer's indent stands in for it. What cannot match, since the
editor shows the note's lines: blank lines stay as written (the viewer
adds and merges blank rows), a code block's fence lines stay as gray
rows at the box's top and bottom, tables stay as written (indented),
and rows wrap by character, not by word. No security benefit; about
330 lines of code and 250 of tests (with LE1 to LE7: about 1 000
and 700). Same rules as LE1 to LE7.

| Step | What | Check |
| --- | --- | --- |
| LR1 (done) | Reveal by word: `live::parse` also returns each element's range (inline tags, inline code, headings, fenced code blocks, list markers, quote `>`s, rules); the view draws as written only the elements the cursor touches (start to end, both ends included) or the selection overlaps, in place of whole lines. About 60 lines | Unit tests: typing a space after `**b**` styles it; the cursor on a heading line shows `#`; a selection reveals what it touches; a property test that every hidden or replaced byte lies in an element (so the cursor is never on something hidden) |
| LI1 (done) | Line layout in `live.rs` (`live/layout.rs`): for each line, its leading markup, the viewer's prefix for its first row and for wrapped rows (section indent, quote bars, list markers or their width, heading icons), and a code line's gray padding, from the same container rules as `md::render`. Not drawn yet. About 150 lines | Unit tests: prefixes for sections, nested lists, quotes in lists, headings in quotes, code in a list |
| LI2 (done) | The view draws the layout: a row's width less its prefix, prefix and padding drawn, leading markup hidden unless revealed (then the section indent and the markup as written), a click on a prefix to the row's start. About 120 lines | Unit tests on the drawn grid; the cursor property test with nested containers |
| LI3 (done) | Same as the viewer: a test renders sample notes in both and compares each text line's start column; decision 0045 and the setup guide updated; fmt, clippy, test, deny, audit, mdbook | The comparison test; review of the diff (format strings, unchecked graphemes, `unsafe`, syscalls, dependencies: expected none) |

## Steps LE1 to LE7 (live editing, experimental; done)

Asked for by the user (2026-11-19) after a complexity warning, as an
experiment: `edit --live NAME` opens a Markdown note in the editor with
its Markdown shown as in Obsidian's live preview. Every line the cursor
or the selection is on is drawn as written, exactly as today; every
other line has its markup hidden and is styled as in the viewer (`# `
gone and the heading colored, `**`, `*`, `~~` and backticks gone, a
`[[link|alias]]` or `[text](url)` shown as its words, list markers as
`•`, dimmed task boxes, quote bars, code blocks gray with their fences
hidden). Tables stay as written. `edit NAME` is unchanged; a text note
opens as usual. No security benefit; about 600 lines of code and 400 of
tests.

How: the buffer, the keys and the undo log stay as they are, so
Crystal's clipboard (Ctrl+C, Ctrl+X, Ctrl+V, Ctrl+A) copies and pastes
the Markdown as written, in both modes. Only drawing changes: a new
module `editor/live.rs` parses the editor's text with pulldown-cmark
(already a dependency) and its source offsets into runs of the text's
own bytes, each shown, hidden or replaced by a fixed string (`•`, `☐`,
`│`), with a style. The view's row walk takes those runs: a hidden byte
is zero columns wide. Every grapheme drawn is still a grapheme of the
note passed through the editor's own check (`shape`, decision 0037),
or a fixed string; nothing the parser decodes (entities, escapes) is
drawn. Up and Down stay by note line, as now; the mouse finds a
grapheme by the same row walk, so a click on a styled line lands on
the character under it. Shift+drag in the terminal copies what is
shown, as in the viewer.

Rules for every step: no new dependency, no new syscall, no change to
Landlock, seccomp or hardening; no note text in an error, a log, a
panic or a format string. Not security related, so no new decision:
decision 0045 is updated in place in LE7. Every step ends with fmt,
clippy, tests, deny and audit green.

| Step | What | Check |
| --- | --- | --- |
| LE1 (done) | `edit --live NAME`: `Open::Edit` carries `live`; the editor's `View` keeps it (`View::live`); a missing note is not created with `--live` (says to create it with `edit NAME` first); a text note opens as usual; the title shows `live` after the name (`live [+]` when changed). Nothing else is drawn differently yet. About 40 lines | Unit tests: `edit --live roadmap` opens note 0 live, `edit roadmap` not live, `edit --live` alone asks which note, `edit --live missing` refused |
| LE2 (done) | `editor/live.rs`: inline markup. `runs(text) -> Vec<Run>` from pulldown-cmark's offset iterator: emphasis, strong, strikethrough and inline code markers hidden, their text styled; links and `[[links]]` shown as their words; headings' `#` hidden, the line colored per level as in the viewer. Not used by the view yet. About 150 lines | Unit tests per element; a property test: runs cover the text in order without overlap, every range on char boundaries |
| LE3 (done) | The view draws live: row walk and drawing take the runs, a hidden byte is zero wide; lines touched by the cursor or the selection are drawn as written. About 120 lines | Unit tests on the drawn grid: a styled line, the cursor's line raw, wrapping by shown width; a property test: any text, any cursor, any width: no panic, the cursor drawn |
| LE4 (done) | Blocks: list markers as `•`, task boxes dimmed `[ ]`/`[x]` as in the viewer, quote bars `│`, code blocks gray with fences hidden, rules `─`. About 100 lines | Unit tests per block |
| LE5 (done) | Mouse and clipboard: clicks and drags on styled lines land on the grapheme under them; Ctrl+C copies the Markdown as written, Ctrl+V pastes it unchanged. Measured in a release build: a live frame costs 4.6 ms for 0.1 MiB, 43 ms for 1 MiB, 370 ms for 8 MiB (as written: 0.2, 1.1, 8 ms), and a cache would help only moving, not typing, so instead of one (the user's choice) a note over 1 MiB (`LIVE_MAX`) is drawn as written, `live` leaves the title, and opening one says so. About 15 lines | Unit tests: a click on a styled word or a heading's icon; copy and paste in live mode; the size limit |
| LE6 (done) | Through the binary: `edit --live` shows a styled note (title `live`, a line away from the cursor without its markup), Ctrl+S saves the Markdown as written (the plain editor shows it again), `edit --live` of a missing note refuses | The binary test `live_edit_styles_and_saves_the_markdown`; checked once that it fails when `--live` opens the plain view |
| LE7 (done) | Acceptance: decision 0045 updated in place, setup guide (`edit --live`), help text, status line; fmt, clippy, test, deny, audit, mdbook | Review of the LE1 to LE6 diff for note text in format strings, unchecked graphemes drawn, `unsafe`, syscalls or dependencies (expected: none) |

## Steps Q0 to Q5 (the mouse in the viewer; done)

Asked for by the user (2026-11-19) after a complexity warning: in the
viewer (and the editor's Ctrl+E preview) a single click on an internal
link follows it, to its note, heading or `^block`; every heading line
gets a gray `>` in the gutter, bold while the mouse is over it, and a
click on it folds or unfolds the section. The keyboard cursor and its
orange `>` are dropped (the user's choice "b"): j/k, the arrows and the
wheel scroll, `y` copies the first note line shown, Tab folds the first
heading shown. Web links stay the terminal's (Ctrl+click, or
Shift+Ctrl+click if Ptyxis gives Crystal the Ctrl+click while it takes
mouse reports): Crystal never opens a URL, since that would mean
starting a process. No security benefit; about 250 lines of code and
350 of tests.

Rules for every step: no new dependency, no new syscall, no change to
Landlock, seccomp or hardening; no note text in a mouse mode sequence, an
error, a log or a panic; mouse modes are off at every prompt, the lock
screen, the shell, on exit, panic and fatal signal, as in decision 0073.
Motion reports (the mouse moving with no button held) never count as
activity: only keys, pastes, clicks and the wheel hold off auto-lock
(decision 0048). Every step is one commit, ends with fmt, clippy,
tests, deny and audit green, then the security check in its row and a
review of that step's diff.

| Step | What | Security check before the commit |
| --- | --- | --- |
| Q0 (done) | Decision 0076 (security related: mouse reports in more screens, motion reports, the auto-lock rule): the viewer's mouse as above; 0073's "no mouse outside the editor" cut to what still holds, 0052 and 0053/0057 (the cursor and its `>`) cut to what still holds; leakage chapter unchanged (reports carry cells, never text). Docs only | The decision states the mode on/off places and the activity rule |
| Q1 (done) | Input and modes: the decoder reads SGR button 35 (moved, no button) as `MouseEvent::Move`; `Screen` takes a mode (off, buttons 1002 for the editor, motion 1003 for the viewer, each with 1006), and every off sequence (`MOUSE_OFF`, the full redraw, the terminal guard's exit and panic paths) turns 1003 off too; `app.rs` resets the auto-lock clock only when a read decodes to something other than `Move`; the editor ignores `Move`. Nothing turns 1003 on yet. About 50 lines | Unit tests: decoding (35 is `Move`, modifiers still drop); every off sequence holds `?1003l`; a read of only motion reports leaves the idle time running, one with a key resets it. The `keys` fuzz target builds (runs skipped) |
| Q2 (done) | The cursor goes: j/k and the arrows scroll a row, Space and PgDn/PgUp a screen, g/G to the ends; `y` copies the first note line shown (a notice when none), Tab folds or unfolds the first heading shown at or above the top; n/N select links and scroll them into view, Enter follows the selected one; the orange `>` and its style are removed; key line and help text. About 60 lines changed | The pager's tests rewritten for scrolling; a property test that any keys keep the scroll in bounds and a selected link shown |
| Q3 (done) | Heading markers: a gray `>` in the gutter on each section's heading line, drawn bold when hovered; `Pager::mouse` (a `Move` over a marker sets the hover, elsewhere clears it; a press on a marker toggles that section's fold; the wheel scrolls 3 rows); the pager records, while drawing, which line each row shows. About 60 lines | Unit tests: hover bold, fold and unfold by click, presses outside do nothing; a property test with any mouse events: scroll in bounds, hover only on a heading row, no panic |
| Q4 (done) | Links by click: while drawing, the pager records each link's cells (`Page::draw_line` reports runs with a link); a press on an internal link follows it as Enter does (note, heading, `^block`, Backspace back), a broken one says why, a web link says to Ctrl+click it; mode 1003 on in the viewer and the preview, off everywhere else. About 60 lines | Through the binary: a click on a `[[note#heading]]` shows that note at the heading, Backspace returns; a click on a heading's `>` folds it; the bytes after `q`, Ctrl+Q, lock and the passphrase prompt hold no `?1003h` after their off sequence; auto-lock still fires with only motion reports sent. Review of the Q1 to Q4 diff (`/security-review`). Done: the binary tests `viewer_clicks_follow_links_and_fold` and `moving_the_mouse_does_not_hold_off_auto_lock`; `/security-review` found nothing at confidence 8 or above, and its one hardening note was taken: input without activity arriving past the limit now locks at once, so a stream of motion cannot keep a wait from ending empty |
| Q5 (done) | Acceptance: setup guide (`view` row, copying with Shift+drag), testing chapter, `scripts/check-mouse.sh` (clicks, hover and folding in Ptyxis by hand, and Ctrl+click or Shift+Ctrl+click on a web link), the status line; fmt, clippy, test, deny, audit, mdbook (long tests and fuzz runs only if the user wants them) | Final review of the whole Q0 to Q5 diff for note text in escape sequences, modes left on, the activity rule, `unsafe`, syscalls or dependencies (expected: none). After the user's check in Ptyxis (Ctrl+click on web links works, clicks on links follow): markers show only under the mouse, bold orange, `v` for an open section and `>` for a folded one, in place of always-shown gray ones |

## Steps J0 to J8 (heading and block suggestions in links; done)

Asked 2026-11-19, after W1 to W6: inside a link, `#` lists the target
note's headings and `#^` its paragraphs, as in Obsidian
([Internal links](https://help.obsidian.md/links)). The user chose A
(headings, and paragraphs that already have a `^id`) and B (any
paragraph: choosing one without an id writes a new `^id` into it, as
Obsidian does), knowing that it adds about 370 to 410 lines of code
plus tests, brings no security benefit, and that B makes Crystal write
a note the user did not open. Rejected (option C): vault-wide `[[##` and
`[[^^`. Scope is fixed. Not included: headings holding `[`, `]`, `|`, `#`
or `^` (left out of the list rather than rewritten), blocks in code,
tables or HTML, and plain-text (`.txt`) notes, which have neither.

Behaviour: `[[name#` lists the headings of the note `name` finds
(`Notes::find`; none when no note or several), `[[#` those of the note
being edited; the text after `#` filters them like note names.
`[[name#^` and `[[#^` list the paragraphs and list items, filtered by
the words of their text, each shown by its first line, its `^id` dimmed
when it has one. Choosing a heading writes `[[name#Heading]]`; a block
with an id, `[[name#^id]]`. A block without one gets a new id, ` ^` and
6 random characters from `a-z0-9`, unique in that note, at the end of
its last line: in the note being edited it goes into the editor's text,
in the same undo step as the link; in another note it is saved at once
through the usual save (`Session::save` with `Change::Body`, the atomic
writer, refused when `vault.age` changed on disk), and only after that
save succeeded is the link written. In the demo notes nothing is saved
and no link is written.

Rules for every step: no new dependency, no new syscall (the ids use
`crypto::fill_random`, already allowed), no change to Landlock, seccomp
or hardening, and no change to `Session::save`, the codec or the atomic
writer: the other note is written only through their existing path. The
list holds note indexes and byte ranges, never copies of note text;
headings and paragraphs are drawn through the grid; none of it reaches an
escape sequence, an error, a log or a panic. Every step is one commit
and leaves Crystal working, ends with fmt, clippy, tests, deny and audit
green, then the security check in its row and a review of that step's
diff for these rules; a check that fails stops the plan until it is
fixed.

| Step | What | Security check before the commit |
| --- | --- | --- |
| J0 (done) | Decision 0075 (security related: Crystal writes into a note the user did not open, and shows another note's text in the editor): when and how the id is written, the save it goes through, demo and conflict refusals, the id's alphabet and source. The architecture chapter's editor part, the leakage chapter (another note's paragraphs on screen in the editor, as `view` already shows them), this plan. Docs only | The decision names every refusal (demo, conflict, a block changed since the list was made) and states that `Session::save` is unchanged; `mdbook build` |
| J1 (done) | `md::blocks(body)`: the paragraphs and list items of a Markdown note, with the same parser and options as the note index: each block's text range, its `^id` if its last line has one (`block_id`, as the index reads it), and where a new id goes (`Block::end`: the end of its last line, before trailing spaces). Code, tables, HTML and headings are not blocks. A list item is its own text, not its nested list. `add_id(body, block, id)` builds the new text in zeroizing memory, parses it again and gives it only when the same blocks come back with the id on the chosen one. Found by the property test and handled: the index's lines end only at `\n`, the parser's also at a lone `\r` (`a\r\r*`: such a block takes no id); and added text can change the parse (`a\n1.` becomes a list once `1.` holds text: `add_id` refuses). Pure, not wired in. About 130 lines | Unit tests (paragraphs, tight and loose lists, nested lists, quotes, `\r\n`, a `^id` already there, text after a code fence). Property tests on random Markdown: every range is a char boundary inside the text; adding ` ^abc123` where a block without id says makes the note index find exactly that id more, and `blocks` then report it on that block alone. A sixth fuzz target `blocks` (its 10-minute run skipped by the user after about 8 minutes clean) |
| J2 (done) | `suggest::target` reads the link being typed with its fragment: `[[name#text`, `[[name#^text`, `[[#text` and `[[#^text`, the name and the text as ranges (`Query`, `Part`); a second `#`, a `^` anywhere but right after `#`, `]`, `[` or `\|` ends it as before. `query` stays the W1 list's (a name with no fragment), so the editor behaves as before until J3. About 50 lines | Unit tests for every form and each character that ends one; the property test (a query is a char-boundary range ending at the cursor) extended to the fragment ranges |
| J3 (done) | Headings: the list's entries index into a `Source` (notes, or one note's headings); `[[name#` lists the found note's headings from the note index (`Notes::headings`), `[[#` and the edited note's own name those of the editor's text (`notes::headings_in`, into zeroizing strings, as the index keeps them), scanned once per link and kept while typing in it: on an 8 MiB note the scan took 185 ms, each key after it about 6 ms. Headings holding `[ ] \| # ^` are left out; a plain-text note has none (`Editor::set_note`, set by `app.rs` on opening and after the first save). Choosing one writes `[[name#Heading]]` and `]]` as for notes; rows are drawn from `Editor::suggestion_label` (`# ` dimmed). About 150 lines | Unit tests (found, ambiguous, missing, folder and `.txt` notes, left-out headings, unsaved own headings, own name, plain text, the scan kept and dropped, a click); a property test that every heading chosen writes a link that resolves, in another note and in the edited one; the drawing property test with heading lists; the editor property test with `#` and headings. Review: the edited note's headings are the only copies, zeroizing, dropped with the list (decision 0075 and the leakage chapter corrected to say so); the canary scan now opens `[[#` on the canary's heading, clean after lock (debug and release) |
| J4 (done) | Blocks: `[[name#^` and `[[#^` list the target's blocks (`Source::Blocks`, `md::blocks` on its saved text or the editor's, kept as ranges in `Editor::blocks`), filtered by the words of their text, each row its first line, the ` ^id` dimmed (labels are now three parts); choosing one with an id writes `[[name#^id]]`, one without shows a notice (J5, J6). Parsed once per link: 137 ms on 8 MiB, each key after it about 4 ms; in the editor's text, typing in the link moves the kept ranges after the link by the change in length, and a block ending on the typed line ends where that line's text does (found by the property test: typing after a trailing space). About 140 lines | Unit tests (listed, filtered, labels, linking by id, the notice, text and missing notes, the edited text's blocks while typing); a property test that every block chosen writes a link that resolves or, without an id, changes nothing; the drawing property test with hostile paragraphs (controls, C1, BiDi, zero-width, tabs): no forbidden character reaches a cell; the editor property test starts in note, heading and block lists and checks the kept blocks equal a fresh parse (300 000 cases once). Review: one unchecked `id.start - 2` made checked; the chosen id is the only copy (zeroizing) |
| J5 (done) | A block without id in the note being edited: a new id (`suggest::new_id`: `fill_random`, 6 characters from `a-z0-9` by rejection sampling of bytes under 252, not one any line of the text already has, at most 8 tries and 64 refills, else a notice) is checked first against the room left and by `add_id` (the note parsed again), then goes in at the block's end and into the link, the later position first, in one undo step; a failure halfway undoes the step. The random source is a field of the editor, `fill_random` outside tests. `syscalls.md` names the new caller of `getrandom`. About 110 lines | Unit tests (ids: alphabet, dropped bytes, taken, failing and empty sources; the block before, after and holding the link; undo and redo; refused by `add_id`, every id taken, no randomness, no room); the block property test with counted ids: 14 bytes more, the link's id is 6 of `a-z0-9` and appears once at a block's end, the link resolves, one Ctrl+Z restores the text; the editor property test reaches new ids with the real source. Review: no note text copied but by `add_id`'s check (zeroizing); the suffix and id on the stack |
| J6 (done) | A block without id in another note: the editor asks the session (`EditorAction::LinkBlock`, a `BlockRequest` of positions and the random id, no note text; mouse and keys both), and `app.rs` finds the block again in the saved text, still without id, has `add_id` check a copy with the id (`NoteText`) and saves it with the unchanged `Session::save(Change::Body)`; only when that save was made does `Editor::link_block` write the link, and only while the cursor is still in that link. Demo notes: nothing saved, nothing written, a notice. A refused or failed save: no link, the notice and the shell message a Ctrl+S failure gives. From the review: `add_id` now refuses a block that is not exactly one of the note's (a kept range ending inside a paragraph would have put ` ^id` where it is not the paragraph's). About 120 lines | Unit tests (the request, taken once, a click too; the link written, one undo step; not written when the cursor left or the link changed; a taken id drawn again; no randomness; that note full; a stale block refused by `add_id`); the block property test saves the id into the other note and checks the link resolves; through the binary: `vault.age` replaced on disk before the choice is refused with the file unchanged, otherwise `links`, unlocked again, finds the new id; demo: `vault.age` byte for byte the same. The canary scan with a block chosen in another note (debug and release). `/security-review` of J1 to J6: no finding at confidence 8 or above; the one low-confidence point fixed by the guard above |
| J7 (done) | Mouse and keys across kinds: clicks, the wheel, Up/Down, Enter/Tab and Esc behave the same for heading and block entries as for notes (one `accept` for all); while a list is open the key line names its kind and keys (`Notes`, `Headings`, `Blocks`, the last saying an ^id is added if missing). About 15 lines | A unit test runs the wheel, arrows, Tab, a click and Esc over heading and block lists; the view test checks the key line for each kind and without a list; the editor property test now sends mouse events too (press, drag, release, wheel, on list rows or text) into note, heading and block lists; through the binary: `a_click_links_a_heading` (the key line names the list, a click on the second row writes `[[plan#Checks]]`, `links` after unlocking again). No security change: drawing goes through the same grid filter, the hint texts are fixed |
| J8 (done) | Acceptance: decision 0045 (the fragment lists, the key line), the setup guide's `edit` row, the testing chapter, `scripts/check-mouse.sh` item 3b (headings and blocks, by hand), the status line; `md::blocks` joins the long property tests (about 6 minutes a million; the run now about 50 minutes). The long tests were stopped at the user's request after md::render, md::safe, md::blocks, ui::wrap, model::name and vault::codec passed; the editor part had found two bugs, both fixed: a link was read across a lone `\r`, where the parser ends a line, so the kept blocks of the edited text went wrong (`suggest::target` now ends lines at `\r` too); a grapheme longer than a grid cell (16 bytes) was laid out 2 columns wide but drawn `?` in 1 (it is now spelled out); both seeds kept, 20 000 cases of each test clean (the `blocks` fuzz hour skipped by the user) | Final review of the whole J0 to J8 diff: no `unsafe`, no dependency (only the fuzz target's entry), no new syscall or file access, every write of another note through `Session::save`; note text reaches no escape sequence, error, log or panic (labels through the grid; non-test slicing bounded by `get`, parser offsets or ASCII finds) |

## Steps W1 to W6 (link suggestions in the editor; done)

Asked 2026-11-19: typing inside `[[` in the editor shows the vault's
notes in a list under the cursor, and typing filters it, as in Obsidian.
The user chose the popup (option A) knowing that it adds code, about 300
to 400 lines with tests, a second input state inside the modeless editor
(decision 0045), and brings no security benefit; the smaller option, Tab
completing inside `[[` like the shell, was declined. Scope is fixed.
Not included: heading (`#`), block (`^`) and alias (`|`) suggestions,
recently opened notes first (Crystal keeps no such history), creating a
note from the list, and suggestions in the shell, viewer or prompts.

Behaviour: the list opens after a key that types or deletes (a
character, Backspace, Delete) leaves the cursor after `[[` (or `![[`) on the
same line, with no `]`, `|`, `#` or `^` between them and the cursor; the
text between is the query. A note matches when every word of the query
is in its name, ignoring case; names whose title starts with the query
come first, then by name (`cmp_ci`); only the best 100 are kept, and typing
more finds the others. An empty query lists every note, up to 100.
At most 8 rows show, scrolled with the highlight. Up and Down move the
highlight (wrapping), Enter or Tab insert, Esc closes the list and typing
opens it again; a typing key edits as usual and filters again, any other
key (arrows, Home, Ctrl keys, the mouse) closes it and acts as usual. No
match closes the list. Inserting replaces the query with the note's
title when no other note has that title, else its full name (`folder/
title`), so the link resolves as `Notes::find` does; the cursor ends after
`]]`, which is added if missing. One Ctrl+Z undoes the insertion.

Rules for every step: no new dependency, no new syscall, no change to
Landlock, seccomp or hardening. The list holds indexes into the names
the session already has (`Notes`), never new copies of note text; names
are drawn through the grid, which drops controls, and the name rules
(0034, 0040) already refuse control, BiDi and invisible characters. No
name reaches an escape sequence, an error, a log or a panic. Every step
is one commit and leaves Crystal working. It ends with fmt, clippy,
tests, deny and audit green, plus the security check in its row. A
check that fails stops the plan until it is fixed. No new decision
entry (not security related): 0045 is brought up to date in place in W6.

| Step | What | Security check before the commit |
| --- | --- | --- |
| W1 (done) | `editor::suggest`, pure functions, not wired in: `query(text, cursor)` finds the open `[[` and the query (or none); `matches(query, names)` filters and orders note indexes; `link_text(notes, index)` gives the title or the full name. About 80 lines | Unit tests (`![[`, a `]`, `|`, `#` or `^` in between, a line break in between, the cursor before `[[`, accents and case); a property test: random text and cursor never panic and the query is always a char-boundary slice inside the text; `link_text` always resolves back to its note through `Notes::find` |
| W2 (done) | `Editor` keeps the list state (`suggest::List`: matching note indexes, highlight, scroll) and `Editor::key_in(key, clipboard, notes)` wraps `key`; while open, Up, Down, Enter, Tab and Esc act on the list, a typing key goes to the text and the list is computed again, any other key closes it. The mouse closes it too (W4 adds clicking rows). Insertion as above, one undo step. The bracket auto-close (B1 to B6) keeps working: `[[` still gives `[[]]`. About 100 lines | Unit tests for each key while open and closed; the editor's property test gains the list keys: cursor and selection stay on grapheme boundaries, the text only changes by typed keys or an insertion of a name; Esc closes, typing reopens; a key the list takes still disarms Ctrl+Q |
| W3 (done) | `View::draw` keeps the cell it drew the cursor in; `View::draw_suggestions(grid, editor, notes)` draws the list over that frame: a box in the code blocks' gray under the cursor's row (above it when there is more room there), at most 8 rows (fewer when fewer fit, the highlight kept shown), from the cursor's column moved left to fit, as wide as the longest shown name, at least 4 columns and at most half the screen, longer names cut with `…`, the folder dimmed, the highlight reversed. Nothing drawn when half the screen is under 4 columns or no row fits. About 90 lines | Tests on the drawn grid: below, above, moved left at the right edge, cutting wide and combining characters, fewer rows than 8, screens too small; a property test over screen sizes, names (wide, combining, emoji) and highlights: the list stays off the title and key lines, never covers the cursor, shows the highlight, and no cell holds a control character |
| W4 (done) | Mouse (decision 0073's reports, no new parser): `View::suggestion_at(column, row)` maps a cell of the last drawn list to its entry; `Editor::mouse_in` wraps `mouse`: a press on an entry links that note, the wheel over the list moves its highlight, a drag or release there does nothing, anything else goes to `mouse`, which closes the list. About 50 lines | Unit tests with presses, the wheel, drags and releases on, beside and past the list, and with it closed; the W3 property test checks that the mouse finds an entry exactly on the gray cells and that the highlighted entry is the reversed row. `position_at` (X3) reads nothing of the list, so its property test is unchanged |
| W5 (done) | Wired in: `app.rs` sends keys through `Editor::key_in` and the mouse through `View::suggestion_at` and `Editor::mouse_in`, and draws the list after the editor (`View::draw_suggestions`), each with the session's `Notes` borrowed, never copied. Ctrl+S is not a typing key, so the list is closed before every save and recomputed from the new names on the next key; lock and Ctrl+Q drop the editor with it. About 15 lines. Measured once: with the list open, a key cost up to 170 ms (release build) in a vault of 100 000 notes, the format's limit, mostly sorting every match; at the user's request ("keep Crystal fast") `matches` keeps only the best 100 (`MAX_MATCHES`, found with `select_nth_unstable_by`, then sorted): up to 45 ms there, the rest being the match itself; a few thousand notes cost a millisecond or two | Through the binary (`link_suggestions_complete_links_by_key_and_click`): `[[ga` and Enter links `garden`, `[[` and a click on the list's second row links `plan`; saved, `links` finds no broken link and the viewer shows both as links. The canary scan's child opens the list on the canary's note, draws it and takes it with Enter: nothing left after lock (debug and release). A unit test that the cut keeps the best 100, not the first, in order. A review of the W1 to W5 diff: no `format!`, `unwrap`, copy of a name or `Debug` outside tests, no `unsafe`, syscall, dependency or change to hardening |
| W6 (done) | Acceptance: decision 0045 states the list in place; the architecture chapter's editor part, the setup guide's editor keys, `scripts/check-mouse.sh` (click a suggestion in Ptyxis), the status line; all checks with `mdbook build`; the long property tests (`scripts/long-tests.sh`) | A final review of the whole diff for names in escape sequences, errors or logs, and for `unsafe`, syscalls or dependencies (expected: none) |

## Steps X0 to X6 (the mouse in the editor)

Approved 2026-11-18 (option C): a click puts the editor's cursor where it
lands, a drag selects, the wheel moves the cursor; double and triple
clicks added 2026-11-19 (X4b) at the user's request. The user chose this
knowing that it adds code, about 250 lines with tests, and brings no
security benefit; earlier refusals: [0041](../decisions.md#0041),
[0052](../decisions.md#0052), [0055](../decisions.md#0055). Scope is
fixed. Not included: scrolling while dragging past the screen's edge
(Shift+arrows extend the selection instead), dragging word by word after
a double click, Shift+click (VTE keeps it for its own selection), and the mouse in the
viewer, the shell or any prompt.

Rules for every step: no new dependency, no new syscall, no change to
Landlock, seccomp or hardening; mouse reports carry only numbers, and no
note text goes into an escape sequence. Every step is one commit and
leaves Crystal working. It ends with fmt, clippy, tests, deny and audit
green, plus the security check in its row. A check that fails stops the
plan until it is fixed.

| Step | What | Security check before the commit |
| --- | --- | --- |
| X0 (done) | Decision 0073: mouse capture in the editor only (mode 1002 for button and drag events, 1006 for SGR reports), never in the viewer, the shell, the lock screen or any prompt; copying out is Shift+drag, the terminal's own selection. 0041's last sentence is cut to point here. The editor chapter, the threat model (A3: a pasted mouse report stays text) and this plan. Docs only | The decision names every place the mode is turned off; `mdbook build` |
| X1 (done) | `shell::keys`: `Key::Mouse { event, column, row }` from `ESC [ < b ; x ; y M/m`. Events: press, drag and release of the left button, wheel up and down; any other button or a modifier held is dropped. Numbers longer than 5 digits, zero or past `u16`, and missing fields drop the report. `MAX_PENDING` grows from 16 to 24, since a full report is 18 bytes. Inside a bracketed paste a report is text. The shell, the pager and questions ignore `Mouse`. About 60 lines. Found by its tests and fixed: a report cut right after its ESC by a full read became Esc plus typed text (a lone ESC is Esc only at the end of a read that did not fill the buffer), and an unknown or too-long CSI sequence left its tail as typed text (CSI now ends at its ECMA-48 final byte, and a too-long one is skipped to it) | Unit tests (reports split across reads, a report inside a paste, every malformed form); a property test that random bytes never panic and the pending buffer stays bounded; a fifth fuzz target `keys` (`src/fuzz.rs`), run for 10 minutes clean |
| X2 (done) | Every place the terminal is handed back or a prompt is shown turns mouse reporting off: `LEAVE_SCREEN` (and so `restore_terminal` after a panic or signal), `CLEAR_SCREEN` (passphrase, lock screen, restore question) and `FULL_REDRAW`. Nothing turns it on yet. Prompts turn reports off, discard waiting input, then show themselves (`discard_input`), so reports sent before go too and nothing typed after the prompt appears is lost (discarding after showing it was tried and lost typed answers). About 20 lines and tests | A test that each of the three byte strings ends mouse reporting; check that prompts still flush pending input (`tcflush` in `term.rs`), so a late report cannot reach a passphrase (where ESC would cancel it) |
| X3 (done) | `editor::View` keeps the area and top row of its last draw. `View::position_at(column, row)` maps a cell back to a byte offset in the text, matching `draw_row`: gutter, tabs, wide characters, hidden characters spelled out as `<U+XXXX>`, past a row's end, past the text's end. `Editor::mouse(event, at)`: a press places the cursor, a drag after a press on the text selects from it (the anchor kept), a release ends that, the wheel moves 3 lines; like a key it ends a typing run and disarms Ctrl+Q. Not wired in yet. About 90 lines | Property tests: every cell maps to a grapheme boundary inside the text; clicking the cell where the cursor is drawn leaves it there; a drag selection is always a valid range. A note with hostile characters maps the same as it draws |
| X4 (done) | Turned on: `Screen` writes `ESC[?1002h ESC[?1006h` while the editor shows and the matching `l` codes when it does not (Ctrl+E preview, Ctrl+Q, lock, suspend). `app.rs` sends the editor's `Mouse` keys to `View` and `Editor`. Clicks on the status line or outside the text are ignored; a drag past the edge stops at the first or last row shown. Auto-lock counts mouse input as activity. About 40 lines. Found in the review: a CSI sequence too long to keep swallowed the ESC of the next one, whose tail became text; skipping now stops at any byte that is not part of a CSI sequence | A test of the bytes `Screen` writes across editor, then preview, then editor, then shell; a test, through the binary where the tests reach the editor, that the bytes after lock contain no turn-on code. Review the X1 to X4 diff (`/security-review`) |
| X4b (done) | Double click selects the word (Unicode word boundaries in its line; a run of spaces or a punctuation mark counts as one), triple click the line with its break, a fourth click starts over: presses at the same place under 400 ms apart, timed in `Editor::mouse` from a time `app.rs` passes in (the monotonic clock, already allowed), so tests set it. A key in between, a later or another place starts over; no drag after a double click. Decision 0073 corrected in place. About 50 lines | Unit test with set times (words, spaces, punctuation, line ends, `\r\n`, accents, a mid-character offset ignored); the property test with random gaps of 0 to 600 ms keeps cursor and selection on grapheme boundaries; the binary test replaces a word and a line |
| X5 (done) | `scripts/check-mouse.sh VAULT`, for what CI cannot click in Ptyxis: click, drag, wheel; Shift+drag copies out what is shown; the wheel still scrolls in the Ctrl+E preview; a click at the lock screen after auto-lock does nothing; Shift+click clears Ptyxis's own selection; after `kill -9`, record what the shell shows and that `reset` clears it. Testing chapter row | The user runs it and reports; any surprise goes back to the step it belongs to |
| X5b (done) | From the user's run of X5: the wheel on the lock screen quit Crystal (VTE sends it as arrow keys there, and any ESC cancelled the prompt): prompts now skip whole escape sequences, only Esc alone cancels (decision 0074, cuts 0016). A selected word seemed to take the space after it: the cursor beside a selection was drawn reversed like the selection; now it is only underlined. About 70 lines | Unit tests and a property test that only typed characters reach a passphrase, split into reads anywhere; Esc, Alt+key and broken sequences cancel; through the binary, arrows at the lock screen and then the passphrase unlock |
| X6 (done) | Acceptance: the setup guide's editor keys, the editor chapter as built, the status line and SUMMARY; all checks with `mdbook build`; the long property tests (`scripts/long-tests.sh`) and the `keys` fuzz target for an hour. In the decoder, an ESC that breaks off a sequence (`ESC [ 1 ESC [ A`) now starts the next one instead of leaving its tail as typed text (reported in the review, fixed at the user's request) | A final review of the whole X0 to X6 diff for note text in escape sequences, for modes left on, and for `unsafe`, syscalls or dependencies (expected: none) |

## Steps K0 to H4 (Phase 8, keys and release)

Approved 2026-11-16 with the user's answers: K4 as one fixed factor, log N 20; K5 dropped; R2 approved; hardware keys wanted (the user owns YubiKeys). Security
first, Crystal minimal. Order: key management (no new dependency, no
sandbox change), then the release work, then hardware keys, whose unlock
design is settled in a decision (H0) before any code. Every step ends
with fmt, clippy, tests, deny and audit green and leaves Crystal working;
tests are automated Rust tests on the real binary where possible, and
anything needing root is a `run0` command the user runs. **Flagged**
marks a step that adds code without a security benefit, or whose cost
is far above its benefit; flagged steps are dropped unless the user
keeps them.

No recovery code (user, 2026-11-16): a forgotten passphrase loses the
notes, on every device, and backups do not help. K0 removes the code and
the commands built on it. Changing the passphrase always makes a new
vault key (user, 2026-11-16: no separate `rotate`): `identity.age`
travels with every sync and backup, so with only a new passphrase every
older copy would still open with the old one and yield the same vault
identity, which opens every later `vault.age`. A user cannot know
whether such a copy is out there, so `passwd` always revokes it.

| Step | What | Why | Size |
| --- | --- | --- | --- |
| K0a (done) | Remove `crystal recover` and `crystal check-code`: `src/recover.rs`, both commands in `cli.rs` and `lib.rs` (the words stay reserved as vault names, so the name rule and the launcher's copy do not change), and their tests (`tests/vault.rs`, `tests/startup.rs`, `tests/sandbox.rs`). `harden::enter_sandbox` and Landlock's `restrict` take the state directory again, not an `Option`: only `check-code` passed none. `VaultIdentity::recipient` is test-only now | The user's choice: one way into the vault and its code less | removes ~600 lines |
| K0b (done) | `init` asks for the passphrase twice and nothing else: no code, no `identity.backup.age`; `src/recovery.rs` and `init::confirm_recovery_code` gone, `init::VAULT_FILES` has three files. `crystal rm` keeps its own list with `identity.backup.age`, so an older vault's backup (and its temp files) is still removed (unit test). An existing `identity.backup.age` is ignored by unlock; the guide will say to delete it by hand, since it still opens the vault with the old code. Tests: `init_asks_only_for_the_passphrase` replaces the code confirmation tests; the pty driver's code-typing markers are gone | Same | removes ~450 lines |
| K0c (done) | The book: decision 0029 deleted and 0064 added (no recovery code; older vaults' `identity.backup.age` deleted by hand), 0004 cut to the vault identity in `identity.age`, 0022, 0027, 0028, 0032, 0036, 0058 and 0059 brought up to date; Storage, Backups, Leakage, threat model (A1, A9 now an old paper), Startup, Sandboxing, Syscalls, Testing, the setup guide (keep the passphrase in a password manager; deleting `identity.backup.age`) and the launcher's comment | The book matches the code | docs |
| K1 | `crystal passwd NAME`: changes the passphrase **and** the vault key (a KEK and DEK change in one; no separate `rotate`). Crash-safe order using age's several recipients, no format change: (1) `vault.age` sealed to the old **and** new recipient (generation +1), (2) `identity.age` (new passphrase, new identity), (3) `vault.age` to the new recipient alone (generation +1). After every step the vault opens with the old or the new passphrase, and a failure says which. Unlock already accepts a two-recipient vault, and the next save writes one recipient | A leaked passphrase or `identity.age` copy opens nothing saved afterwards | ~150 + ~200 tests |
| K1a (done) | `VaultRecipient::encrypt_with` and `format::seal_moving` (two recipients); `src/passwd.rs`: `Rekey` with the three steps, the rollback counter after each `vault.age`, the stamp check (a `vault.age` changed on disk is never replaced), `VERSION` for a format-1 vault, and errors that say which passphrase opens the vault (`Reached`). Seven unit tests: the full change (an old `identity.age` copy opens nothing afterwards), a stop after step 1 and after step 2, failed writes at each step (`FailAt`), a changed `vault.age`, fixed messages. No debug CLI flag is needed: the tests call the steps one at a time. Mutation-checked: step 1 sealed to the new key alone fails three tests | The core, testable without a terminal | ~280 with tests |
| K1b (done) | `crystal passwd NAME` (`cli.rs`, `lib.rs::passwd_vault`): refused before any prompt for a missing vault or a sync-conflict copy, like unlock; the sandbox before the first prompt; the current passphrase, then the new one twice (20 characters, 0028), so no decrypted vault waits on a prompt; then unlock (pin, counter) and, for an older vault, the `restore` question with the auto-lock limit; then `Rekey::run`. `passwd` is not a reserved vault name (the command always comes first, as with `unlock`). Tests: `passwd_changes_the_passphrase`, `passwd_refusals_change_nothing` (wrong current, short new, a cancel at each prompt), `passwd_asks_before_accepting_an_older_vault`, `passwd_waits_inside_the_sandbox` (also in release; mutation-checked), and `passwd` in `commands_check_the_vault_before_prompting` | The command | ~45 + ~150 tests |
| K1c (done) | Decision 0065 (`passwd` changes passphrase and vault key; the three writes; what it cannot take back); 0004, 0028, 0032, 0058 and 0059 name `passwd`; Storage (vault directory, key design), Startup (steps 6 and 10), Sandboxing (section 3), Syscalls (`passwd` reads and checks like unlock), threat model A1 and A5, setup guide ("Changing the passphrase"), roadmap status | The book matches the code | docs |
| K4 (done) | scrypt as **one fixed factor, log N 20** (decision 0066; 1 GiB, about 2 s per unlock), chosen by the user over a per-vault setting. `crypto::ENCRYPT_LOG_N` 20, `harden::MEMLOCK_FLOOR` 2 GiB (half holds scrypt); decryption keeps the absolute cap of log N 22 (`MAX_DECRYPT_LOG_N`), not the factor plus 4, so a planted file cannot ask for 16 GiB. Files at log N 18 still open (unit test); `crystal passwd` rewrites them at 20. Tests: policy table, `passphrase_files_use_log_n_20`, the refusal of log N 21 at the 2 GiB floor; the vault suite runs about twice as long (96 s). 0026 and 0027 cut to their rules; setup guide (2097152 KiB), storage open question closed, threat model A1, startup, sandboxing, syscalls, testing | 4 times the work per passphrase guess | ~15 lines, tests, docs |
| K5 (dropped) | Plaintext export: dropped by the user for now (it would need a change to the rule that only ciphertext is written, a Landlock rule outside the vault, and leaves plaintext on an SSD) | | |
| R1 (done) | Reproducible builds (decision 0067). `packaging/build-release.sh` sets `--remap-path-prefix` for the checkout (`/crystal`), Cargo's registry under both spellings (on secureblue `/home` is a symlink to `/var/home`), and the toolchain's `rust-src` (rustc maps `/rustc/<commit>` back to it when installed) to `/rustc/<commit>`; Cargo's `trim-paths` is unstable on 1.99. `packaging/check-reproducible.sh`: two clean clones of `HEAD`, offline, different directories and Cargo homes; same SHA-256 (`c408d7a0…` for 0ccec15) and no home path left (47 before). Mutation-checked: without the registry remap the hashes differ and 32 paths show. Found: the login name `user` is an ordinary word, so the check looks for paths only | Anyone can check the binary was built from this source; no user name in the binary | ~40 lines script |
| R2 (done, then dropped by decision 0072: Cargo hashes the wrapper's install path, so builds differed between machines) | `cargo auditable`: `cargo-auditable` =0.7.7 (released 2026-10-02, not yanked) installed with `cargo install --locked`; `build-release.sh` runs `cargo auditable build` and refuses to build without the tool. The binary gains a 982-byte `.dep-v0` section; `cargo audit bin` finds 64 dependencies and no advisory; `check-reproducible.sh` still gives identical hashes (`74e2abeb…`) and no home path | A shipped binary can be checked for advisories without its source | ~6 lines script, docs |
| R3 (done) | Signed releases (decision 0069): two `ed25519-sk` keys, one per YubiKey (`crystal-release-1` `SHA256:P39EbN2y…`, `-2` `SHA256:b9cJShmQ…`), made by the user; `packaging/allowed_signers` (principal and namespace `crystal-release`); `packaging/sign-release.sh KEY` refuses uncommitted changes, builds, writes `SHA256SUMS`, signs with a touch and verifies. Acceptance passed with both keys on 7e162e7 (binary `74e2abeb…`, the same as the reproducibility check): genuine files verify; a changed `SHA256SUMS`, a changed binary and the wrong namespace are refused. Open: publishing the keys outside the repository before a public release | A replaced download is detected before install | ~35 lines script, one file |
| R4 (done) | Installation guide: "Getting a binary you can trust" (verify the signature, then the hash; check the keys against a copy published elsewhere, with both fingerprints; or rebuild and compare the hash), then `install` and `restorecon -F`; the setup guide points there. The immutable-flag section stays as it was. The `run0 chattr +i` check is the user's, below | The documented install is the checked one | docs |
| P1 (done) | `.github/workflows/release-build.yml`: CI builds every `v*` tag (and on demand) with `build-release.sh`, read-only token, prints the commit and hash. Its first runs differed from the local build; the host linker was replaced by the toolchain's `rust-lld` (decision 0071) and `cargo-auditable` dropped (decision 0072, its path entered the crate hashes). Since then CI and local both give `833c18b1…` | A second, independent builder before signing | ~40 lines |
| P2 (done) | `packaging/publish-release.sh TAG KEY`: clean tree, `HEAD` is the tag, GitHub's tag is the same commit, CI's run succeeded; builds, compares with CI's hash, signs only if equal, publishes after a `y`. Each refusal tested in a scratch clone | A release cannot be signed from a build no one else reproduced | ~75 lines |
| P3 (done) | Decision 0071 names the script; `development/releasing.md` (the maintainer's procedure); roadmap | The book matches the code | docs |
| H0 | Decision only: how a hardware-key vault unlocks while the sandbox starts before the first prompt (0059) and is never weakened. Proposed: the age plugin (e.g. `age-plugin-yubikey`) is spawned **before** the sandbox, Crystal's only exec (CLAUDE.md allows exactly this), with stdin and stdout pipes, no terminal, stderr discarded and a cleared environment; then Crystal enters the sandbox and does everything else inside it: parsing `identity.age`, the age plugin protocol over the open pipes (a new parser of hostile input: bounded, fuzzed), the PIN and touch prompts on Crystal's own prompt, decryption. The plugin runs in its own SELinux domain (`crystal_plugin_t`, pcscd only), never in `crystal_t`. Lock on such a vault wipes and exits, since no new plugin can be started inside the sandbox. `identity.age` goes to one or more hardware keys (age allows no passphrase beside them); with no recovery code, a lost or broken key loses the notes, so two keys (a second recipient, no new file) are strongly advised. To settle in H0: how Crystal knows the plugin's name before reading `identity.age` (a fixed public file like `VERSION`, versus a header peek outside the sandbox, which would put a parser back outside), and where the plugin binary may come from (not a `PATH` search, A5). Rejected: `execve` in the allowlist, a broker process, a plugin kept alive for the lock screen, and FIDO2, PIV or TPM spoken by Crystal itself (own protocol code, P-256, a construction outside age, 0042) | The design must exist before code, as for 0059 | decision, book |
| H1 to H4 (wanted; YubiKey) | H1 the plugin protocol client (`src/age_v1/plugin.rs`, unwrap side) with a fuzz target and a test-only fake plugin; H2 spawning before the sandbox, the unlock path, lock exits, seccomp (`wait4` to reap the child, if needed) and `syscalls.md`, sandbox tests that `exec` still dies afterwards; H3 `crystal add-key NAME` (the plugin wraps the file key for its recipient); H4 the SELinux plugin domain, built as the user, loaded with `run0 semodule -i`, and a manual check with the real device. Benefit is real but only with a hardware key: a phished passphrase is useless and `identity.age` cannot be guessed offline. Cost: Crystal's first exec, a new hostile-input parser, external software (the plugin), a second SELinux domain, the launcher stays passphrase-only. The user owns YubiKeys and wants it; built after H0 is approved | Asked in the plan | ~850 lines total, ~40 policy |

Order of work: K0a, K0b, K0c, then K1a, K1b, K1c (K2 dropped, K3 folded into K1), K4;
R1 to R4; H0; H1 to H4 after H0 is approved. Phase 8 acceptance: two
clean builds in different directories give identical hashes, and the
signature verifies; also, a `passwd` interrupted after any step still
opens with the old or the new secrets.

## Steps S0 to S12 (Phase 6, the sandbox)

Approved 2026-11-15, every step; S10 (bubblewrap) stays, not urgent, last. Testing
is local (this machine: kernel 7.3.3, Landlock ABI 11): CI comes later
(S0), and until then CI may fail from S3 on if its runner has no ABI 9.
Security first: Landlock and seccomp go in before anything else in this
phase, then the tests that prove them, then the outer layers. Every
step ends with fmt, clippy, tests, deny and audit green, and leaves
Crystal working.

| Step | What | Why | Size |
| --- | --- | --- | --- |
| S0 (skipped) | Skipped by the user (2026-11-16); the sandbox tests run locally. CI runs only what needs no Landlock (decision 0070, 2026-11-16). Was: CI: a runner or VM with Landlock ABI 9 or newer, never a weaker mode (sandboxing section 9); first a probe printing the runner's kernel and ABI | From S3 on, Crystal refuses to start below ABI 9, so every pty test fails on an older runner. Deferred by the user: the sandbox is tested locally first | ~10 lines YAML, then the fix |
| S1 (done) | Decision 0059 and the book: the sandbox is entered **before the first passphrase prompt**, not after the identity is decrypted; startup steps 8 to 11 and sandboxing sections 1 and 3 reordered. Code comments naming step 8 as unlock follow in S3, with the code | The lock screen already re-unlocks inside the sandbox (0048), so the first unlock needs no syscall the sandbox lacks; moving it in puts the parsers of `identity.age` and `vault.age` (hostile input, A1) and scrypt inside Landlock and seccomp | docs only |
| S2 (done) | Dependencies: `landlock` 0.4.7 (MIT/Apache-2.0; brings `enumflags2`, reuses `libc` and `thiserror`) and `seccompiler` 0.5.0 (Apache-2.0/BSD-3; no default features, so no serde). Exact pins, `deny.toml` checked | Both already chosen in [Dependencies](../design/dependencies.md); Landlock and BPF by hand would need `unsafe` in the crystal crate | Cargo.toml, lock |
| S3 (done) | `src/harden/landlock.rs`: ABI 9 hard requirement, rules from the vault and state fds already open (vault and state: read, write, truncate, make and remove files; no `REFER`, `EXECUTE`, `MAKE_DIR`, `REMOVE_DIR`, `IOCTL_DEV`), TCP bind and connect handled with no rule, signal and abstract-socket scopes. Called from `harden::enter_sandbox` at the point S1 fixes | The file layer: a bug or a bad crate can no longer read `~/.ssh` or other vaults, nor reach D-Bus or Wayland sockets | ~150 lines |
| S4 (done) | Syscall set collected locally: `src/harden/seccomp.rs` (23 syscalls, by number from `libc` =0.2.191, a direct dependency for its constants only, adding no crate) ran with the log action, uncommitted, through the debug and release suites; the audit log (`run0 ausearch`, run by the user) named `fcntl` and `prlimit64`; a positive control (no `fsync`) proved the log works; 7 runtime syscalls were shown unneeded. `fcntl` in debug builds is std's `debug_assert_fd_is_open`; in release only the resume after a suspend. Committed in kill mode; [Syscalls](../reference/syscalls.md) lists the allowlist | The allowlist comes from what Crystal really calls, not from memory | syscalls.md, ~80 lines |
| S5 (done) | `src/harden/seccomp.rs`: kill-process default and argument rules: `ioctl` only the five terminal requests (so `TIOCSTI` and `TIOCLINUX` kill), `kill` only own pid and `SIGSTOP`, `fcntl` only `F_DUPFD_CLOEXEC` and musl's follow-up `F_SETFD FD_CLOEXEC` (plus std's `F_GETFD` in debug builds), `prlimit64` only reading `RLIMIT_MEMLOCK`, `mmap` without `PROT_EXEC`; `mprotect` not allowed at all. No `openat` flag rule: the filter cannot tell callers apart, and Landlock already limits the paths. Unit test: the filter compiles with 23 syscalls. Mutation-checked: no `TCFLSH` kills every prompt, `kill` with another signal kills the suspend | The syscall layer: no `socket`, `execve`, `ptrace`, `io_uring`, `clone` and no `TIOCSTI`, even if Landlock had a hole | ~150 lines |
| S6a (done) | Debug-only `--sandbox-check-for-test CHECK` (the `*-for-test` naming; release refuses it) and `tests/sandbox.rs`: reading `~/.ssh/id_ed25519`, creating a file outside, and reading another vault are denied with `EACCES`; `/proc/PID/status` shows `NoNewPrivs: 1`, `Seccomp: 2`, one filter; `/proc/PID/mem` unreadable. Mutation-checked: without Landlock the three file checks report `ALLOWED`. Found: std's `File::open` makes musl call the old `open` syscall, which seccomp kills, so the checks use rustix `openat` like the rest of Crystal | Proof that the file layer holds, and the status from outside | ~110 + ~120 lines |
| S6b (done) | Seccomp checks, each dying by `SIGSYS` (exit 159): `socket`, `socketpair`, a thread, `memfd_create`, `mkdirat`, `FIONBIO` (an `ioctl` outside the five), `SIGCONT` to the parent, `exec`; unit test that `TIOCSTI` and `TIOCLINUX` are not in the list. Landlock alone (debug-only `harden::enter_landlock_only_for_test`): TCP connect, a live pathname UNIX socket, `mkdirat`, the parent signal and `exec` refused (`EACCES`, `EPERM`). Mutation-checked per check; found that `socketpair`, threads, `memfd_create` and other ioctls are stopped by seccomp only | Each layer must hold even if the other had a hole (sandboxing section 1) | ~200 + ~60 lines |
| S7 (done) | The refusal without Landlock, end to end: debug-only `--hide-landlock-for-test` (a one-rule seccomp filter: `landlock_create_ruleset` gets `ENOSYS`, as from a kernel without Landlock), test `refuses_to_start_without_landlock` (exit 1, the ABI 9 message, no prompt; positive control reaches the prompt). Mutation-checked: best-effort mode is still refused by the status check; without it Crystal reached the prompt and the test failed | Planned as a unit test of the message; the real path is tested instead, without a VM or `unsafe` | ~30 + ~25 lines |
| S8 (done) | `recover` and `check-code` enter the sandbox right before the recovery code prompt, after the data directory is closed; `check-code` (reads, changes nothing) passes no state directory, so Landlock grants the vault alone (`enter_sandbox` takes `state` as an `Option`). The existing pty tests (`recover_*`, `check_code_*`, including the `restore` path) pass inside it; new test `recover_and_check_code_wait_inside_the_sandbox` reads `Seccomp: 2` from outside, also in release; mutation-checked for each command. `init` and `rm` stay outside | Same protection for the other commands that parse `identity.backup.age` | ~25 + ~20 lines |
| S9 (done) | SELinux module in `packaging/selinux/` (decision 0061): `crystal_t`, `crystal_exec_t`, `crystal_vault_t`, `crystal_state_t`; built as the user, installed with `run0`. A full pty session ran in `crystal_t`, permissive first: the one denial (`read` on the home directory) was answered in the code (`O_PATH` for `HOME` and the walk) and the module narrowed (no `filetrans_pattern`, which also granted read and remove on the parents); the same session then logged none, and passed in enforcing mode. Found: `restorecon` needs `-F` (`home_bin_t` is customizable) | A layer Crystal cannot switch off itself | ~110 lines policy, a few lines Rust |
| S10 (done) | `packaging/crystal-sandboxed.sh` (decision 0063): bwrap with all namespaces, only `HOME` in the environment, the binary, this vault and the state directory; Crystal's name rule checked before any path is built; never creates the state directory (wrong label). The module lets `unconfined_bubblewrap_t` enter `crystal_t` (with `nnp_transition`, `nosuid_transition`), found because Crystal would otherwise stay in bwrap's domain. Checked in a scratch HOME: a session works, the other vaults do not exist inside, no network. The `crystal_t` check through bwrap (needs the hardened install) was skipped by the user | An outer layer Crystal does not set up itself | ~60 lines script, ~10 lines policy |
| S11a (done) | Library and program split, no behavior change: `src/main.rs` became `src/lib.rs` (`fn main` is `pub fn run`), a five-line `src/main.rs` calls `crystal::run()`. The modules stay private, so dead code is still reported; nothing else is exported. Found: a library with public modules (tried on a scratch copy first) would have hidden dead code | The fuzz targets need a library to call | ~20 lines |
| S11b (done) | `fuzz/`, its own workspace (decision 0062): `libfuzzer-sys` =0.4.13, `Cargo.lock` started from the root one, `deny.toml` adds NCSA only there; `src/fuzz.rs` under `cfg(fuzzing)` only (render, sanitize, age with decrypt, round-trip and damaged-file modes, vault), plus a fixed X25519 key under the same `cfg`. Stable 1.99 with `--sanitizer none --debug-assertions` works, so no nightly. One hour each, all four in parallel: clean (render 5.7 M runs, sanitize 58 M, age 5.6 M, vault 696 M) | Finds parser bugs property tests miss; the sandbox limits what such a bug can do, fuzzing removes the bug | ~110 + ~80 lines |
| S12 | Book pass done: introduction, roadmap status and plan, `testing.md` (the old sandbox row, no `cargo vet` or `cargo geiger`, the outside review now due), `syscalls.md` (the second table is every use, before and inside the sandbox; the obsolete log-mode paragraph cut), threat model A4 and A6 (no `cargo vet`, which was never set up; the three layers), sandboxing header, leakage. Then `/security-review` of the Phase 6 changes | The book matches the code; the review mirrors Phases 4 and 5 | docs |

Order of work: S1, S2, then S3 to S7 one per turn, then S8, S9, S11,
S12, then S10; S0 skipped. Phase 6 acceptance: every check in
[Sandboxing](../design/sandboxing.md) section 9 passes locally (passed
2026-11-16); CI and the `crystal_t` check through the launcher were
skipped by the user.

## Steps G1 to G5 (code stands out in the viewer; done)

Asked 2026-11-18: code in a gray box with rounded corners. Flagged as no
security benefit (about 80 to 120 lines in `src/md/render.rs` plus
tests); the user chose both parts. It weakens nothing: the block only
arranges already sanitized text and adds fixed padding, every cell goes
through the grid, and the `render` fuzz target covers the new path. After
seeing G3 the user dropped the border: a gray block is enough.
Inline code cannot have rounded corners (a cell is a rectangle, and
Nerd Font half circles are not in standard fonts), so it gets a gray
background. No new decision (not security related).

| Step | What | Why |
| --- | --- | --- |
| G1 (done) | Inline code (`` `x` ``): yellow on a dark gray background (256-color 236), no padding (a padding space could be where a line wraps) | Visible in a line of text |
| G2 (done) | A code block's lines are collected until its end, as a table's cells are, and drawn there; drawn exactly as today, so every existing test passes unchanged | The block needs the widest line first |
| G3 (done) | A gray block: each line after a gray space, padded to the widest line plus one; no border (drawn first, then dropped by the user), so no extra rows and every line keeps its number; fenced and indented blocks alike, an empty block as one gray row | The block itself |
| G4 (done) | A line wider than the screen wraps inside the gray block; with fewer than `MIN_CELL` columns for text it is drawn unpadded (still gray); blocks inside lists and quotes take their prefix | Narrow windows and nesting |
| G5 (done) | Module comment, `dependencies.md` (renderer row), setup guide `view` row, roadmap; all checks, and the `render` fuzz target run (10 minutes) | The book states what is drawn |

## Steps B1 to B6 (editor closes brackets; done)

Asked 2026-11-18: the editor closes brackets as you type, so wikilinks
(`[[` gives `[[]]`) and links (`[text](url)`) close too. Flagged as no
security benefit (about 60 to 100 lines in `src/editor.rs` plus tests);
the user chose the full version. The pairs are `()`, `[]` and `{}`;
quotes and backticks stay unpaired (`don't`). Pastes are never paired.
Code fences get no exception. No new decision (not security related):
0045 is brought up to date in place.

| Step | What | Why |
| --- | --- | --- |
| B1 (done) | Typing `(`, `[` or `{` with no selection inserts the pair, cursor between, but only when the next character is whitespace, a closing bracket or the end of the text (`(word` stays `(word`) | The pairing itself, without getting in the way before a word |
| B2 (done) | Typing `)`, `]` or `}` when the same character follows the cursor steps over it | Otherwise the pair gives `))` |
| B3 (done) | Backspace between an empty pair (`(\|)`) deletes both | Undoes a pair typed by mistake in one key |
| B4 (done) | An opening bracket with a selection wraps it (`[` twice turns `Note` into `[[Note]]`), the wrapped text stays selected | Typing over a selection with `(` would otherwise delete it |
| B5 (done) | Undo: a pair, a step-over, a pair deleted and a wrap are each part of the typing run (one Ctrl+Z); the proptest's keys include the brackets, so cursor and selection stay on grapheme boundaries | The new paths handle every keystroke of note text |
| B6 (done) | Decision 0045 and the setup guide's `edit` row say what the editor closes; roadmap status; all checks | The log states only what is in force |

## Steps N1 to N5 (note types shown, not typed; done)

Asked 2026-11-15: a note's type (Markdown or text) is chosen when it is
created and shown dimmed after its name (`Linux Kernel · markdown`),
never as an extension; `mv` cannot change it; `edit` creates a missing
note after asking, and `new` goes. The vault format stays: a title ending
in `.txt` still marks plain text (decision 0038), only hidden.

| Step | What | Why |
| --- | --- | --- |
| N1 (done) | `md::render::shown`: a name without its `.txt`, and its kind; `view`, `edit`, `rm` and `mv` find `todo` stored as `todo.txt` | The shown name must be the one you type |
| N2 (done) | `edit NAME` with no such note asks "Create it?" (y), then the type (m or Enter: Markdown, t: text); `new` removed | User's request: one command opens or creates |
| N3 (done) | `mv` keeps the type: a text note keeps its hidden `.txt`; a typed `.txt` is refused | User's request |
| N4 (done) | `ls`, tag lists, `find`, `search`, `links` and backlinks show `NAME · markdown` or `NAME · text` (the type dimmed); completion offers the shown names | User's request |
| N5 (done) | Decision 0038 brought up to date (no new decision: the change is not security related), 0033 and 0045 command lists, overview, storage, setup guide, roadmap status; all checks | The log states only what is in force |

## Steps A1 to A3 (`crystal unlock NAME`)

Proposed 2026-11-15 together with a centered passphrase box and art beside
the prompt; the user kept only the command (decision 0058).

| Step | What | Why |
| --- | --- | --- |
| A1 (done) | `crystal unlock NAME` opens a vault; a bare `crystal NAME` and an empty command line are refused without echoing the word; `unlock` is not reserved | User's request: every action is a named command |
| A2 (done) | Pty tests start Crystal with `unlock`; `rejects_bare_vault_name` | Tests follow the command |
| A3 (done) | Decision 0058 (cuts 0032), 0023 and 0033, setup guide, backups, sandboxing launcher (`"$bin" unlock "$@" "$name"`); all checks | Book rule in CLAUDE.md |
| W1 (done) | The cow's balloon gets its top border; `crystal unlock` asks under the cow saying "Welcome to Crystal!" | User's request, in place of the dropped art |
| W2 (done) | The welcome and lock screens are centered once when the prompt opens (no redraw on resize; top left when too small); `init`, `recover`, `check-code` unchanged; decision 0058 and setup guide | User's request; about 25 lines, no box |
| C1 (done) | The `Passphrase:` line on the middle row, the cow just above it | User's request |
| C2 (done) | Every passphrase prompt is drawn again on a resize (the resize pipe in `next_keys`), keeping the keys typed; `read_public_line` ignores it | User's request; about 40 lines, no new syscall |
| C3 (done) | Pty test `resize_redraws_the_prompt_and_keeps_the_keys`; decision 0058, setup guide, startup step 6 (left stale by A3), syscalls.md rows | Book rule in CLAUDE.md |
| T1 (done) | Centering and redraw removed again (replaces W2, C1, C2): both cow screens are fixed text at the top left; `read_passphrase_sized` and `size_or_fallback` gone, a resize at a prompt is ignored; pty test `resize_keeps_the_prompt_and_the_keys` | User's request: simpler |
| T2 (done) | Decision 0058 cut in place (no new decision: UI only), setup guide, syscalls.md rows, roadmap; all checks | Book rule in CLAUDE.md |

## Steps L1 to L4 (viewer line-number fixes)

Proposed 2026-11-15, after the user reported three bugs; the user then
asked for the viewer to show no numbers at all.

| Step | What | Why |
| --- | --- | --- |
| L1 (done) | Past the last numbered line j keeps the cursor and scrolls the rows after it into view; k likewise before the first | j went on onto wrapped and empty rows |
| L2 (done) | A table's `\|---\|` line counts as blank (not numbered, not counted); j skips the border under the header | Its number was missing |
| L3 (done) | A code fence (```` ``` ````, ```` ```rust ````, `~~~`), also on a list item's line (`` - ```rust ``), counts as blank | Its number was missing |
| G1, G2 (done) | The viewer's gutter is the bold orange `>` and a blank, without numbers; the editor keeps them | User's request |
| L4 (done) | Decision 0057 (cuts 0053 and 0055), setup guide, dependencies; all checks | Book rule in CLAUDE.md |

## Steps V1 to V5 (viewer and editor line fixes)

Proposed 2026-11-15, after the user reported five bugs. Clicks moving the
cursor (and the orange cursor highlight that went with them) are skipped
for now: mouse capture costs about 250 lines with no security benefit
(0052's reasons still hold).

| Step | What | Why |
| --- | --- | --- |
| V1 (done) | Tables narrower than the screen stay boxed: columns that fit their share keep their width, the rest share what is left; each cell wraps inside its column, a table row is as tall as its tallest cell, shorter cells padded; the row's number on its first screen row only. Unboxed only when a column would get fewer than 3 characters. About 120 lines in `md/render.rs`, tests, escape goldens | A narrowed window broke tables into unboxed text |
| V2 (done) | Line numbers count written lines only: a blank (or whitespace-only) line gets no number and is not counted, so numbers run 1, 2, 3; one counting function used by the viewer and (V4) the editor; `y` still copies the right line. About 15 lines | Numbers jumped (1, 3, 5) over blank lines |
| V3 (done) | j/k and Up/Down move to the next or previous row that has a number (skipping wrapped rows, blank rows and table borders); the screen shows the whole line when it fits. The mouse wheel follows, since the terminal turns it into arrows (no mouse capture). About 30 lines in `pager.rs` | The cursor stopped on rows without a line of their own |
| V4 (done) | The editor gets the same gutter: numbers dim, right-aligned, none on blank lines or wrapped rows, dropped below 20 columns of text; the text area narrows by the gutter. About 50 lines in `editor/view.rs`, tests | The two views show the same numbers |
| V5 (done) | Decision 0055 (partly replaces 0053's numbering and 0045's "no line numbers"; status lines updated), the viewer and editor chapters, setup guide, SUMMARY; fmt, clippy, test, deny, audit, mdbook; one commit | Book rule in CLAUDE.md |

## Steps F1 to F4 (second Phase 5 review; done)

Approved 2026-11-15. The review found that the `restore` question waits
with the vault decrypted and no time limit. The lock balloon's wording
after `lock` was left as it is.

| Step | What | Why |
| --- | --- | --- |
| F1 (done) | The two-clock idle time moves from `app` to `term::Idle` | The prompts need the same clock |
| F2 (done) | `read_public_line` takes a limit; the `restore` question after an unlock passes auto-lock's, and with no key for that long Crystal quits, accepting nothing ([decision 0048](../decisions.md#0048)) | The decrypted vault waited behind the question for good |
| F3 (done) | Pty test `restore_question_times_out` (keys restart the time; the next unlock asks again) | Mutation-checked: no restart, or no limit, fails it |
| F4 (done) | Decision 0048 in place, startup step 11, leakage, syscalls, setup guide, this table | The book matches the code |

## Steps R1 to R7 (Phase 5 review fixes)

Approved 2026-11-14, after a security review of Phase 5.

| Step | What | Why |
| --- | --- | --- |
| R1 (done) | Auto-lock's idle time is the longer of the monotonic and wall clocks; each wait at most 5 s (decision 0050) | The monotonic clock stops while the computer sleeps |
| R2 (done) | `suspend_locks_first_then_stops` checks that the save happened before the stop | It passed when Crystal stopped first and locked after resuming |
| R3 (done) | A test that a key resets the idle timer | No test failed without the reset |
| R4 (done) | Every prompt, the lock screen too, turns bracketed paste off and shows the cursor | A pasted passphrase began with ESC and quit Crystal |
| R5 (done) | The canary scan types its `search` into the shell and fills the completion names (the canary is also the note's title); testing.md says what the scan cannot see (grid cells, the top of the stack, the loop itself) | It overstated what it covers |
| R6 (done) | Docs: the `ioctl` row in Syscalls, `TCFLSH` in the sandbox's ioctl allowlist, the miri line in Testing | They did not match the code |
| R7 (done) | A release-only test that the debug-only flags are refused (`cli::tests::release_refuses_the_test_hooks`) | Checked only by hand |

## Steps M0 to M6 (Phase 5)

Approved 2026-11-14. Each step ends in a commit with passing checks and is
approved before it starts.

| Step | What | Why |
| --- | --- | --- |
| M0 (done) | Decisions 0048 (lock and auto-lock) and 0049 (shell at the top), this plan, the chapters | Fix the behavior before code |
| M1 (done) | The shell starts at the top: the prompt follows the output until the screen is full; `clear` returns it to the top. The setup guide | Decision 0049 |
| M2 (done) | The zeroizing allocator in `crates/zalloc` (zero on free and realloc), installed by `sys`; the only `unsafe` code | Freed copies of note text must not outlive a lock |
| M3 (done) | `lock`: the session ends and everything from the vault is wiped (notes, indexes, recipient, shell output and history, clipboard); the cow lock screen asks for the passphrase again in the same process (a wrong one asks again, Esc or Ctrl+C quits, an older vault asks for `restore`). Unsaved edits are saved first once auto-lock can lock an open editor (M4) | Decision 0048 |
| M4 (done) | Auto-lock after 5 minutes without a key or paste, in the shell, pager and editor | Decision 0048 |
| M5 (done) | `SIGTSTP` locks, then suspends; ignored at the passphrase prompts and questions | A stopped Crystal holds no notes |
| M6 (done) | Acceptance: the canary scan finds no note text in memory after lock; status and book updated | Ends Phase 5 |

## Steps P0 to P5 (the paste report, before Phase 5)

Approved 2026-11-14. Each step ends in a commit with passing checks and is
approved before it starts.

| Step | What | Why |
| --- | --- | --- |
| P0 (done) | Decision 0047 (a changed paste is reported, no question before pasting, no HTML conversion), this plan | Fix what is built, and what is not and why, before code |
| P1 (done) | `shell::keys`: the paste cleaning tells whether it dropped a control or BiDi character or replaced broken bytes; `Key::Paste` carries it as `cleaned` next to `cut` | The report needs the fact from the one place that cleans |
| P2 (done) | Editor: after a cleaned paste, the status line says "Untrusted input sanitized and pasted safely." until the next key; a clean paste shows nothing (counts dropped by the user, 2026-11-14). The setup guide says so | What the user sees |
| P3 (done) | Shell: the same line in its output (not when the paste was cut: the cut is said instead) | The shell takes pastes too |
| P4 | Dropped: ask before a changed paste (decision 0047, Alternatives) | |
| P5 (done) | Check whether Ptyxis removes ESC from pasted text, so a pasted `ESC [ 201 ~` cannot end a paste early; record the result in the threat model. Result: Ptyxis 50.1 (VTE 0.84.1) pastes ESC as `␛`, so it cannot | The one paste risk only the terminal can close |

## Steps E0 to E7 (Phase 4, the editor)

Approved 2026-11-10. Each step ends in a commit with passing checks and is
approved before it starts.

| Step | What | Why |
| --- | --- | --- |
| E0 (done) | Decision 0045 (a simple modeless editor; replaces 0041's automatic copy), this plan, the chapters | Fix the keys and the memory rules before more editor code |
| E1 (done) | `editor::buffer`: zeroizing text buffer grown by hand (copy, wipe the old one), freed bytes overwritten, capped at 8 MiB; grapheme steps; the undo log (200 steps). Pastes keep their line breaks; the shell flattens them | Every later step edits through it; property tests that undo restores the text exactly and grapheme steps land on boundaries |
| E2 (done) | Keys: Shift + arrows, Home and End; pastes up to 8 MiB with a notice when cut (the shell too); Ctrl+Z becomes a key and keyboard suspend goes (`SIGTSTP` still suspends); syscalls.md and the as-built notes | The editor's keys reach it; less special-casing in `term.rs` |
| E3 (done) | `editor::Editor`: the 0045 keys as a terminal-free state machine, like the pager | Tested key by key |
| E4 (done) | The editor's view (soft wrap, tabs, hidden characters spelled out, status line) and Ctrl+E to the viewer and back, previewing unsaved text | Drawing on the grid; property tests that no cell holds a forbidden character and the cursor stays on screen |
| E5 (done) | Saving: the session holds the notes and the recipient (the identity is wiped after unlock); `VERSION` before the first format-2 `vault.age`, generation, counter, indexes; a save over a `vault.age` changed on disk is refused; `edit NAME`, `new NAME`; the acceptance tests (strace, kill -9 during saves) | A usable editor that never writes plaintext and never leaves a broken vault |
| E6 (done) | `mv OLD NEW` rewriting `[[links]]` (keeping `\|shown text` and `#fragment`); `rm NAME`, confirmed with `y`, final | The remaining note commands of 0033 |
| E7 (done) | Phase 4 acceptance, the book finished, status updated | Ends Phase 4 |

## Steps C1 to C3 (done, before Phase 4; undone by steps PQ0 to PQ27)

Replace the `age` crate with Crystal's own implementation of the age v1
format (decision 0042, deleted: [0093](../decisions.md#0093) brought the
`age` crate back), approved
2026-11-09. Each step ends in a commit with passing checks and is approved
before it starts.

| Step | What | Why |
| --- | --- | --- |
| C1 (done) | `src/age_v1/`: base64, Bech32, header and MAC, STREAM, scrypt and X25519 stanzas, `encrypt` and `decrypt`, ported from age 0.12.1; the C2SP/CCTV vectors (`scripts/import-cctv.sh`, `tests/corpus/age-cctv/`); cross-checks with the `age` crate both ways up to 32 MiB; property tests at a million cases | Build and prove the replacement while the old code still runs |
| C2 (done) | `crypto.rs` and `vault/format.rs` switch to `src/age_v1/`; `age` becomes a dev-dependency for the cross-checks; existing vaults and identity files open unchanged; syscalls, architecture and threat-model chapters updated | Crystal encrypts with its own age code |
| C3 (done) | `age` crate removed (`secrecy` already went in C2); before that it wrote `tests/corpus/age-rage/`, which the moved tests now use; integration tests use `check-code`, `recover` and unlock; `deny.toml` has no advisory exception and one duplicate (`syn`); `Cargo.lock` 160 → 78 crates (decision 0043) | No age crate anywhere; the one check lost (age reading a 32 MiB file Crystal wrote) is listed in decision 0043 |

## Earlier steps (Phase 3)

Each step ends in a commit with passing checks and is approved before it
starts.

| Step | What | Why |
| --- | --- | --- |
| D1 (done) | Decisions 0032 to 0036 and the book (docs only) | Fix the design before the code changes, so every step has a written target |
| L1 (done) | Fixed locations (0032, now [0078](../decisions.md#0078)), with syscalls.md and the startup chapter's as-built notes updated: `crystal init NAME`, `crystal NAME`, `crystal recover NAME`, `crystal check-code NAME`, `crystal rm NAME`; remove `add`, `remove`, `--at`, DIR, `config.age` and the configured-path walk; `NAME.pin` and the counter in the state directory | Removes about 1,200 lines and the largest untrusted-path surface before anything new is built |
| L2 (done) | Vault format 2 ([0034](../decisions.md#0034)): folders, name rules, no tags field (tags live in the text), reading format 1, the `VERSION` rule | The shell addresses notes by name; the format must be settled before notes can be created |
| L3 (done) | Restore acceptance at unlock ([0036](../decisions.md#0036)) | Makes restores from restic work; small, and it touches the unlock code L1 just simplified |
| L4 (done) | Sanitizer and `SafeText` ([0037](../decisions.md#0037)); the Markdown renderer and plain text notes ([0038](../decisions.md#0038)), with bounded nesting, golden and property tests | `view` needs it; the main defence against hostile note content (A3) |
| L5 (done) | Shell core ([0033](../decisions.md#0033)): prompt line in zeroizing memory, quoting, scrollback and history in memory | The frame every command runs in |
| L6 (done) | L6a: indexes (names, `#tags`, `[[links]]`) and `ls`, `tags`, `find`, `search`. L6b: `view` (the pager: links with `#heading` and `#^id`, backlinks) and `links`. L6c: Crystal's own clipboard (`y`); no system clipboard ([0041](../decisions.md#0041)) | A usable read-only Crystal |
| L7 (done) | Tab completion; the escape-injection corpus with golden files; long property-test runs (`scripts/long-tests.sh`, weekly in CI); invisible characters refused in names ([0040](../decisions.md#0040)) | Ends Phase 3 with its acceptance tests |

## Plan

Phases, each ending in a commit with passing acceptance tests; security layers (hardening, crypto, integrity) come before features, and the sandbox goes in once the syscall set is stable.

1. **Phase 0: Skeleton and policy.** Workspace with the `crystal` crate (modules `harden`, `term`, `cli`, `crypto`, `vault`, `backup`, `model`, `md`, `ui`, `sys`) and the `zalloc` allocator crate. Release profile, musl target, `#![forbid(unsafe_code)]`, `deny.toml`, CI running clippy with warnings denied, tests, `cargo deny check`, `cargo audit`.
   - Accept: `file crystal` reports a static binary; CI is green.
2. **Phase 1: Hardening bootstrap and terminal guard.** Steps 1 to 7 of the startup order; alt screen, raw mode, panic hook, signal handling.
   - Accept: `gdb -p` fails; `VmLck` is non-zero; a forced panic leaves a clean, cleared terminal.
3. **Phase 2: Crypto and vault format.** `crystal init` (including `identity.backup.age`, sealed to a recovery code, and `crystal recover`; decision 0029), unlock, `identity.age`, single vault blob, Padmé padding, atomic writer, generation counters in the state directory. Built with a config file and configurable vault paths; redesigned to fixed locations by decision 0032 (step L1; now 0078).
   - Accept: round-trip property tests; tamper suite refuses swapped, truncated and bit-flipped vaults; an older vault needs `restore`.
4. **Phase 3: Shell and viewer.** Own screen grid (decision 0031), the Crystal shell (decision 0033), vault format 2 (decision 0034), renderer and sanitizer, the pager with Obsidian links and backlinks, full-text search, Crystal's own clipboard (decision 0041), completion. Steps above.
   - Accept: the escape-injection corpus renders as inert text; the renderer and sanitizer property tests run clean for a million cases each; no note text reaches the terminal's scrollback, stdout or disk. The shell's `lock` command moves to Phase 5, with auto-lock.
5. **Phase 4: Editor** (done; the strace check runs in CI). A simple modeless editor on the grid ([decision 0045](../decisions.md#0045)): arrows, Home/End, PgUp/PgDn, selection with Shift, Ctrl+C/X/V with Crystal's own clipboard (the system clipboard is the terminal's Ctrl+Shift+C/V), Ctrl+Z/Y undo and redo, Ctrl+S save, Ctrl+E to the viewer and back, Ctrl+Q close; about 850 lines. Then `edit`, `new`, `mv` (rewriting links), `rm` (confirmed, final), save (writing `VERSION` before the first format-2 `vault.age`, decision 0034), Syncthing conflicts detected, never merged: a conflict copy is refused at unlock and a save over a changed `vault.age` is refused (decision 0045). Steps E0 to E7 above.
   - Accept: `strace` shows only ciphertext writes inside the vault; kill -9 during save never corrupts the vault.
6. **Phase 5: Memory hygiene and comfort.** Zeroizing allocator, auto-lock after 5 minutes and the shell's `lock` command, lock on suspend (decision 0048), the shell starting at the top (decision 0049). No settings and no vault format change. Steps M0 to M6 above.
   - Accept (passed 2026-11-14): the canary scan finds no plaintext after lock.
7. **Phase 6: Sandbox** (done; steps S0 to S12 above). Landlock (ABI 9, hard requirement; ABI 10 since decision 0077) and a seccomp allowlist with argument rules, entered before the first passphrase prompt (decision 0059); the debug-only `--sandbox-check-for-test CHECK` and `tests/sandbox.rs`; the SELinux module (decision 0061); fuzzing in its own workspace (decision 0062). The optional bubblewrap launcher (S10, decision 0063). CI (S0) skipped.
   - Accept: the checks in [Sandboxing](../design/sandboxing.md) section 9 pass, including that `socket`, `execve` and opening `~/.ssh` are killed or denied (passed locally 2026-11-16; CI skipped).
8. ~~**Phase 7: Backups.**~~ Dropped (decision 0036): backups are left to restic, borg or any file-level tool; Crystal only accepts a restored, older vault after the word `restore` (step L3), and `crystal check-code NAME` checks the recovery code (step L1).
9. **Phase 8: Keys and release.** age plugin unlock (YubiKey or TPM), optionally a second hardware key, passphrase change, a new recovery code, and key rotation (with an optional stronger scrypt setting, see Storage, Open questions), explicit plaintext export with a warning, reproducible builds, signed releases, per-user install to `~/.local/bin` with the optional immutable flag ([Installation](../guide/installation.md)). Steps K0 to H4 above (proposed): no recovery code any more (K0, user 2026-11-16); `passwd` always makes a new vault key (K1); K4 (stronger scrypt) and K5 (plaintext export) are flagged for dropping; hardware keys are settled in a decision (H0) first.
   - Accept: two clean builds produce identical hashes; the signature verifies.

A usable daily driver exists after Phase 4; Phases 5 and 6 are what make it meaningfully more secure than gocryptfs plus an editor.
