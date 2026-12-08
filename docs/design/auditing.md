# Auditing Crystal

A starting point for anyone reviewing Crystal's security: where untrusted
bytes come in, where plaintext goes, which properties the code keeps and
which test or tool checks each one. Everything here links to the design
chapters and decisions that explain it; the [threat model](threat-model.md)
names the attackers (A1 to A9).

## Reading order

`src/` holds only `lib.rs` and `main.rs`; every module sits in one of
eight folders, one per layer, listed here in reading order ([decision
0099](../decisions.md#0099)). Each folder's `mod.rs` says what its layer
trusts and what it keeps; read it first.

1. `src/lib.rs` and `src/startup/`: the crate-wide lints
   (`forbid(unsafe_code)`), then the startup order (`startup/mod.rs`,
   from the first line to the shell), the command line (`cli.rs`),
   unlock (`unlock.rs`), and `init`, `passwd` and `rm`.
2. `src/os/`: `harden.rs` and `harden/` (rlimits, non-dumpable, no new
   privileges, `mlockall`, the environment allowlist, Landlock and
   seccomp: [Startup](startup.md), [Sandboxing](sandboxing.md)), then
   `term.rs` and `term/` (bytes from the terminal, the passphrase prompt).
3. `src/storage/`: `crypto.rs`, the only module that calls the `age`
   crate ([decision 0093](../decisions.md#0093)) and the only types that
   hold keys, passphrases and ciphertext (the review checklist for the
   age boundary, also for every age update, is in
   [Roadmap, steps PQ0 to PQ27](../development/roadmap.md)); then
   `vault.rs` and `vault/`: the file formats, the atomic writer (the only
   way Crystal writes a file), rollback and pins.
4. `src/notes/`: `session.rs` (the unlocked vault and saving),
   `index.rs` (the indexes built at unlock), `model.rs` (`NoteText`).
5. `src/md/`: `safe.rs` first, then the renderer: note text to text safe
   for the screen.
6. `src/ui/`: `grid.rs` and `frame.rs`, the last steps of bytes to the
   terminal.
7. `src/screens/`: `shell/keys.rs` (pastes and other bytes from the
   terminal) first, then the shell, editor, viewer and session loop.
8. `src/checks/`: the property tests at every trust boundary and the
   fuzz entry points (tests and fuzz builds only).

Every file starts with a `//!` header saying what it does and which
decisions it implements, and the files that handle untrusted input say
what they trust; every file has one job. A module's tests longer than
about 300 lines are in a `tests.rs` beside it.

## Trust boundaries

| Boundary | Untrusted input | Code | What stops it | Checked by |
| --- | --- | --- | --- | --- |
| Files on disk (A1) | `identity.age`, `vault.age`, `VERSION`, `*.gen`, `*.pin` | `vault::public_file::read_bounded`, `crypto::decrypt_*` (the `age` crate), `vault::padme::unpad`, `vault::codec::decode` | Size caps before reading and before age parses, the header at most 8 KiB ([0098](../decisions.md#0098)); no symlinks or FIFOs; age checks the header MAC before the payload; every limit and name rule after decryption; errors are fixed text, age's never formatted | age's own tests (C2SP/CCTV in its CI), `crypto` tests (flipped bits, truncation, appended bytes, armored files), `crypto::tests::hostile_bytes_are_refused`, `hostile_input::vault_bytes_never_panic`, fuzz targets `age` and `vault`, Go age round trips by hand |
| Note text to the terminal (A3) | Any note: Markdown, HTML, escape sequences, BiDi | `md::safe::sanitize`, `md::render`, `ui::grid::put_str`, `ui::frame::draw` | Three layers each turn a control or BiDi character into visible text; links are clickable only for http, https and mailto ([0037](../decisions.md#0037), [0054](../decisions.md#0054)) | `hostile_input::notes_reach_the_terminal_as_text_only` (parses the bytes of every frame), the grid and frame tests, fuzz targets `render` and `sanitize` |
| Terminal input (A3) | Keys, pastes, mouse reports, theme replies | `shell::keys::Decoder`, `term::prompt` | Fixed-size zeroizing buffers; a paste is text only, cleaned of controls; escape sequences at a prompt are skipped or cancel ([0047](../decisions.md#0047), [0074](../decisions.md#0074)) | `hostile_input::terminal_input_decodes_to_safe_keys`, `term::prompt` tests, fuzz target `keys` |
| Arguments and environment | `argv`, `HOME` (no other variable is read) | `startup::cli`, `harden` (environment allowlist) | Names checked before use; errors never echo arguments | `startup::cli` tests, `tests/startup.rs` |
| Dependencies (A4) | Every crate in `Cargo.lock` | | Pinned versions, `cargo deny`, `cargo audit`, and the sandbox around all of them ([Dependencies](dependencies.md)) | CI |

## The path of plaintext

Decryption: `crypto::decrypt_with_identity` → age's `Decryptor` (header,
MAC, then STREAM, read into a zeroizing buffer as large as the
ciphertext, so it never grows) →
`vault::padme::unpad` → `vault::codec::decode` → `model::NoteText`
(zeroizing; no `Debug`, `Display`, `Clone` or `Serialize`, checked at
compile time by `assert_not_impl!`).

Display: `notes` (indexes, zeroizing) → `md::safe::SafeText` (the only
input the renderer draws) → `ui::grid` → `ui::frame` → `/dev/tty`. Note
text never reaches stdout, stderr, a log, an error or a panic message.

Saving: the editor's `editor::buffer` (grown by hand, the old copy wiped)
→ `session::save` → `vault::codec::encode` → Padmé → age's `Encryptor` →
`crypto::Ciphertext` → `vault::atomic_write`, which takes only
`Ciphertext` or `PublicBytes`: no other type can be written, and only
`crypto` can make a `Ciphertext`.

Wiping: every freed allocation is zeroed by `zalloc`, the global
allocator; secrets also live in `Zeroizing` buffers sized once so they
never reallocate; all memory is locked (`mlockall`), core dumps are off
and the process is non-dumpable. Checked by the canary scan
(`no_note_text_in_memory_after_lock`, [Testing](../development/testing.md)).

## Where `unsafe` is

Only in `crates/zalloc` (the wiping allocator, about 90 lines). Every
block has a `SAFETY` comment (`deny(clippy::undocumented_unsafe_blocks)`);
its tests ran clean under Miri, with tree borrows and strict provenance,
on 2026-12-02. The `crystal` crate is `forbid(unsafe_code)` in every
non-test build; a test may use `unsafe` only to read memory it checks for
wiping. Dependencies that use `unsafe` (rustix, landlock, seccompiler,
signal-hook, the RustCrypto and dalek crates) are listed, with why each
is needed, in [Dependencies](dependencies.md); they run inside the
sandbox like the rest of Crystal.

## Invariants and their checks

| Invariant | Where it is kept | Checked by |
| --- | --- | --- |
| Only ciphertext and three fixed public formats are ever written | `vault::atomic::Payload` | The type system; `strace_shows_only_ciphertext_written` (ignored: it needs ptrace capabilities; last passed 2026-11-14, [Testing](../development/testing.md)) |
| Code that reads untrusted bytes cannot panic on an index | Lints denied in `crypto`, `vault`, `md`, `shell::keys` ([0088](../decisions.md#0088)); the age crate's parsers are age's | Clippy in CI; each remaining index carries its reason |
| A generated passphrase is 10 BIP39 English words joined by spaces, each from 11 fresh random bits ([0097](../decisions.md#0097)) | `crypto::Passphrase::generate`; the list `src/storage/crypto/bip39-english.txt`, SHA-256 `2f5eed53a4727b4bf8880d8f3f199efc90e58503646d9ff8eff3a2ed3b24dbda` (the published BIP39 English list; `sha256sum` it) | `word_list_has_the_bip39_shape`, `eleven_bits_split_the_draw_exactly`, `generated_passphrase_has_ages_form`; Go age opens a file sealed with such a passphrase (`scripts/check-go-age.sh`) |
| No age error or panic goes unseen ([0093](../decisions.md#0093)) | Every `age::DecryptError` and `EncryptError` matched by variant into its own `CryptoError` ([0096](../decisions.md#0096)), the payload by `io::ErrorKind`, shown by each wrapper (`UnlockError`, `VaultError`, `SaveError`, `PasswdError`, `InitError`); `let_underscore_must_use` and `unused_result_ok` denied in `crypto`, `vault`, `unlock`, `session`, `passwd`, `init`, `app::editing`; no `catch_unwind` | Clippy in CI; `error_messages_are_one_distinct_sentence_each`, `each_damage_reports_its_own_cause`; a panic's report (component, a literal message only, no location, [0096](../decisions.md#0096)) and exit 101 in `tests/startup.rs` |
| Nothing a note contains acts on the terminal | Three sanitizing layers | `hostile_input`, fuzzing |
| Parsing time is linear in the input | `md` passes, the line counter, search (KMP) ([0080](../decisions.md#0080), [0087](../decisions.md#0087)); the rule below | `md::render`'s growth tests: every hostile shape at 8 times the size must take under 16 times as long, from 8 to 64 KiB on every `cargo test` and up to 8 MiB in `scripts/long-tests.sh`; `a_long_line_is_scanned_once`, `math_fences_alone_on_their_line` |
| No executable memory, no network, no new processes after startup step 9 | seccomp allowlist, Landlock ([0059](../decisions.md#0059), [0089](../decisions.md#0089)) | `tests/sandbox.rs`, run by `cargo test` before every commit (not in CI, whose kernel lacks Landlock ABI 10, [0070](../decisions.md#0070)) |
| A release binary is exactly what the source builds | `packaging/build-release.sh` ([0067](../decisions.md#0067), [0071](../decisions.md#0071)) | Two builders compare hashes before a release is signed ([0069](../decisions.md#0069)) |

## Keeping passes linear

A note can be 8 MiB, and while the vault is open nothing else runs:
Crystal is single-threaded, so a slow pass also holds off auto-lock.
Review AV6 found two passes whose time grew with the square of a line:
each cheap on short lines, so no ordinary test noticed. Both had the same
shape, and the rule against it is:

**Code run once per row, event, match or position never searches back to
the start, or forward to the end, of its line or text, nor scans a whole
list for its own entry.** Red flags inside such a loop: `rfind('\n')`,
`find('\n')`, `text[..at]` searched or counted, `.lines().nth(…)`,
`split_inclusive` from a fixed start, `lines::count(&text[..at])`,
`.iter().find(…)` or `.position(…)` over a list as long as the note (a
table's rows, the sections, the folds). Once per frame or once per note
is fine. Use instead:

- a cursor that only moves forward, keeping what it found (the line
  counter `model::lines::Counter` keeps the line's start, end and answer);
- an index built once, such as a list of line starts searched by binary
  search (the editor's row starts; a live table's rows, the viewer's
  sections and the runs its folds hide, all in line order);
- only the bytes that decide the answer (`md::math_fence` reads only the
  blanks next to its `$$`).

A key does no whole-note work it can reuse: live mode's parse is kept
by the editor until the text changes (`Editor::parsed`), so moving the
cursor parses nothing and an edit parses once, and the viewer keeps the
lines its folds hide until a fold or the page changes.

A new hostile shape that once made a pass slow goes into `md::render`'s
`SHAPES`, which every growth test runs.

## Tools

Run by every commit (CLAUDE.md): `cargo fmt`, `cargo clippy -D warnings`,
`cargo test`, `cargo deny`, `cargo audit`, `cargo vet`, the fuzz build. Run by hand
when the code they cover changes: `scripts/check-go-age.sh` (Go age
round trips, also on every update of the `age` crate), `scripts/long-tests.sh` (property tests at a million
cases, and the growth test up to 8 MiB), fuzz campaigns (fuzz/), coverage (`cargo llvm-cov`) and mutation
testing (`cargo mutants`) on `crypto` and `vault`, and Miri on
`zalloc` (`cargo +nightly miri test` in `crates/zalloc`).

Reporting a vulnerability: see `SECURITY.md` at the top of the
repository.
