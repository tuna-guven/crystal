# Dependencies

As few direct dependencies as possible (Crystal is meant to be minimal and auditable), all pure Rust, no async runtime, no C libraries. Crates that handle secrets or untrusted input are pinned exactly in `Cargo.toml`.

| Need | Crate | Notes |
| --- | --- | --- |
| Screen grid and widgets | Crystal's own (`ui::grid`, `ui::screen`) | No ratatui: Crystal used a fifth of it and got 28 crates ([decision 0031](../decisions.md#0031)) |
| Display width | `unicode-width` =0.2.3 (no default features, so no `cjk` tables) | Columns a grapheme takes; no dependencies, `forbid(unsafe_code)` (decision 0031) |
| Grapheme clusters | `unicode-segmentation` =1.13.3 | A character with its combining marks, or an emoji sequence, fills one cell; no dependencies (decision 0031) |
| Terminal backend | Crystal's own (`term`) | Raw mode, alternate screen and key reading already live in `term::TerminalGuard`; the frame is drawn to `/dev/tty` by Crystal, not `crossterm` ([decision 0031](../decisions.md#0031)) |
| Editor widget | Crystal's own | Phase 4, on the grid, modeless (decision 0045); `tui-textarea` needs the full `ratatui` and `crossterm` (decision 0031) |
| Markdown parser | `pulldown-cmark` =0.13.6 | `default-features = false`: no HTML writer, no `getopts`; Crystal writes the renderer |
| Encryption format | `age` =0.13.0 (no default features: no `legacy` X25519, `plugin`, `armor`, `async`, `ssh` or CLI helpers) | The vault key is an `age::pq` identity (ML-KEM-768 + X25519 through `hpke`, `x-wing` and `ml-kem`), passphrases age's scrypt stanza; called only from `src/storage/crypto.rs` ([decision 0093](../decisions.md#0093)). It brings the primitives (`chacha20poly1305`, `scrypt`, `x25519-dalek`, `ml-kem`, `hkdf`, `hmac`, `sha2`, `sha3`), held by `Cargo.lock`. Mandatory parts Crystal never calls: its error translations (`i18n-embed`, `fluent`, `rust-embed`, with build-time proc macros), the NIST curves of `hpke`'s `nistp` feature (`p256`, `p384`, `p521`, `crypto-bigint`) and `futures` (through `cookie-factory`) |
| Embedded files | `rust-embed` =8.14.0 (`debug-embed`, `deterministic-timestamps`) | Not used by Crystal: declared only for two features of age's copy. `debug-embed`: debug builds embed age's translations too, instead of reading them from disk at run time, which Landlock denies; `deterministic-timestamps`: no file times in the binary, so release builds stay reproducible ([decision 0067](../decisions.md#0067)). Adds no crate |
| Secret types | `zeroize` =1.9.2 | `Zeroizing<Vec<u8>>` and derive `ZeroizeOnDrop` for plaintext, passphrases and keys. age's `SecretString` (its `secrecy` re-export) carries passphrases and the key's text into age. The vault identity is a `Box`, not a `SecretBox` ([decision 0013](../decisions.md#0013)) |
| Serialization | `serde` + `postcard` | Compact, schema-light, small attack surface for the vault contents |
| Syscalls | `rustix` | prctl, setrlimit, mlockall, fsync, renameat without writing `unsafe` yourself |
| Filesystem sandbox | `landlock` =0.4.8 | Restrict file access to the vault and state directories. Supports Landlock ABI up to 10 ([decision 0077](../decisions.md#0077)); no raw Landlock syscalls, which would need `unsafe` ([Sandboxing](sandboxing.md) 5.1). Brings `enumflags2` and its derive macro (build time); `libc` and `thiserror` were already in the tree ([decision 0060](../decisions.md#0060)) |
| Syscall filter | `seccompiler` =0.5.0 (no default features, so no `json` and no serde_json) | Pure Rust BPF builder from Firecracker (rust-vmm); avoids the C libseccomp; depends on `libc` only ([decision 0060](../decisions.md#0060)) |
| Syscall numbers | `libc` =0.2.191 | Only its constants: the x86_64 syscall and ioctl numbers of the seccomp allowlist, so none is typed by hand. Already in the tree through `landlock`, `seccompiler` and `signal-hook`, so declaring it adds no crate ([decision 0060](../decisions.md#0060)); calling its functions would need `unsafe` |
| CLI args | `lexopt` | Tiny; you only parse a vault path and a few flags |

**About age and rage:** Crystal's files are age files, readable by any age implementation with post-quantum keys (Go age 1.3 or later, rage on the age crate 0.13 or later). Crystal uses rage's library, the `age` crate, itself: a hand-ported copy (`src/age_v1/`, until decision 0093) would trail every age release and be reviewed by fewer people. Never shell out to the `rage` or `age` binary, which would need `execve` and push plaintext through pipes.

**Test-only dependencies:** `proptest` =1.12.0 (property tests), not in the binary. `Cargo.lock` holds 170 crates, 123 of them in the binary (79 and 50 before decision 0093).

**Audits:** `cargo vet` (CI, `supply-chain/`) checks that every crate in `Cargo.lock` is either audited, by Crystal or by an imported audit set (Mozilla, Google, the Bytecode Alliance, Zcash, ISRG), or listed as an exemption. At the start (2026-12-02) 20 crates were covered by imported audits and 57 were exemptions: the list of crates still waiting for a review. With the `age` crate (decision 0093), 44 are covered in full or in part and 124 are exemptions (2026-12-04), `age`, `age-core`, `hpke`, `ml-kem` and `x-wing` among them. A new or updated crate fails CI until it is audited or exempted on purpose ([decision 0090](../decisions.md#0090)).

**Fuzzing-only dependencies:** `libfuzzer-sys` =0.4.13 (libFuzzer's driver; brings `arbitrary`, and `cc`, `jobserver`, `shlex` and `find-msvc-tools` at build time to compile libFuzzer's C++; license `(MIT OR Apache-2.0) AND NCSA`) lives in `fuzz/`, a separate workspace with its own `Cargo.lock` and `deny.toml` (the only place NCSA is allowed). Crystal's lock file, its `cargo deny` check and its binary never contain it ([decision 0062](../decisions.md#0062)). `fuzz/Cargo.lock` started from the root lock file, so every crate Crystal ships is fuzzed at the version it ships.

**Code that runs at build time:** unsandboxed, on the machine that builds Crystal, so a compromised one could change the binary (security review AV8, 2026-12-06). Build scripts: `curve25519-dalek`, `getrandom`, `libc`, `mime_guess`, `num-traits`, `parking_lot_core`, `proc-macro2`, `pulldown-cmark`, `quote`, `rustix`, `rustversion`, `serde`, `serde_core`, `signal-hook`, `thiserror` (1 and 2). Procedural macros: `curve25519-dalek-derive`, `displaydoc`, `enumflags2_derive`, `futures-macro`, `i18n-embed-fl`, `i18n-embed-impl`, `pin-project-internal`, `proc-macro-error-attr3`, `rust-embed-impl` (which reads age's translation files into the binary), `rustversion`, `serde_derive`, `thiserror-impl` (1 and 2), `zeroize_derive`. They are covered by `cargo vet` like every other crate, and two release builds on different machines must give the same hash ([decision 0067](../decisions.md#0067)). Nothing runs before `main` in the binary itself: it has no static constructors.

**Release build:** no build tool beyond the pinned toolchain: `packaging/build-release.sh` is a plain `cargo build`, with no wrapper, since Cargo hashes a wrapper's install path into Crystal's crate hashes. A release's dependency list is the `Cargo.lock` of its commit ([decision 0072](../decisions.md#0072)).

**Avoid:** `tokio` or any async runtime, HTTP clients, `clap` (large for this job), syntax highlighters (`syntect`), `tui-markdown` or other ready-made renderers, image crates, file watchers, logging crates that write files, `rpassword` (read the passphrase yourself in raw mode).

**Release profile:** `lto = true`, `codegen-units = 1`, `strip = true`, `overflow-checks = true`, keep `panic = "unwind"` so `Drop` zeroizes on panic. Target `x86_64-unknown-linux-musl` for a static binary. Put `#![forbid(unsafe_code)]` on the crate: on the library `src/lib.rs`, which holds the whole program and exports only `run` (so its modules stay private and dead code is still reported; it exists for the fuzz targets, step S11), and on the five-line `src/main.rs` that calls it. The zeroizing allocator, the only `unsafe` code, lives in a separate workspace crate `crates/zalloc` (no dependencies, `no_std`); the `os::alloc` module only installs it, which needs no `unsafe`. Debug builds optimize it (`[profile.dev.package.zalloc]`), as they do scrypt, since every free runs its wipe.

# Build vs reuse

Reuse anything that is hard to get right and well reviewed (crypto, parsing, terminal I/O); build everything that defines Crystal's security properties.

| Component | Decision | Size estimate | Why |
| --- | --- | --- | --- |
| Encryption | Reuse the `age` crate, with RustCrypto and dalek under it | n/a | Never roll your own crypto, nor keep a copy of someone else's: age's own code is the reviewed one, and post-quantum keys come with it ([decision 0093](../decisions.md#0093)) |
| Markdown parsing | Reuse `pulldown-cmark` | n/a | Parsers are where bugs live |
| Unicode width and graphemes | Reuse `unicode-width` + `unicode-segmentation` | n/a | Unicode tables change with each release |
| Grid, wrapping and widgets | Build | 600 lines | Crystal uses a grid, a diff and a status line; ratatui would bring 28 crates (decision 0031) |
| Terminal output | Build | 150 lines | Crystal already owns the tty; every byte to the terminal passes through its code (decision 0031) |
| Sandbox plumbing | Reuse `landlock` + `seccompiler` | n/a | Kernel ABI details are easy to get wrong |
| Vault format | Build | 600 lines | Defines integrity, rollback and metadata hiding |
| Atomic writer | Build | 80 lines | Ciphertext-only, temp + fsync + rename + dir fsync |
| Markdown renderer | Build | 450 lines | `md::render`: GitHub and Obsidian Markdown ([decision 0080](../decisions.md#0080)) as styled, wrapped lines over the sanitized text, plain text for `*.txt`; one pass, no recursion, lines kept flat ([decision 0038](../decisions.md#0038)); each line knows the note line it shows, for the pager's j/k and `y` ([decision 0053](../decisions.md#0053)), counting lines with text only, as the editor does ([decision 0057](../decisions.md#0057)); tables wider than the screen wrap inside their box ([decision 0055](../decisions.md#0055)); code on a gray background, a code block as a gray block padded to its widest line |
| Sanitizer | Build | 90 lines | Spells out C0, C1 (ESC, CSI) and BiDi controls, and every grapheme that hides an invisible character ([decision 0046](../decisions.md#0046)), as dimmed `<U+XXXX>` in every rendered span; only its `SafeText` reaches a widget ([decision 0037](../decisions.md#0037)) |
| Wikilink and backlink index | Build | 200 lines | Simple map over titles, rebuilt on unlock |
| `search` and its panel | Build | 1 010 lines | Case-insensitive search of names and text, tags and links both ways, the three combined, for the shell and a search panel with live results ([decision 0087](../decisions.md#0087), [decision 0092](../decisions.md#0092)) |
| Terminal guard | Build | 120 lines | Alt screen, raw mode, clear on exit, panic hook, signals |
| Hardening bootstrap | Build | 150 lines | prctl, rlimits, mlockall, env scrub, tty checks |
| Passphrase prompt | Build | 60 lines | Reads from /dev/tty in raw mode into zeroizing memory |
| Zeroizing allocator | Build | 40 lines | GlobalAlloc wrapper that zeroes on free and on realloc |
| Editor | Build | 850 lines | On the grid, in zeroizing memory, modeless (decision 0045); `tui-textarea` needs ratatui and crossterm (decision 0031) |

The zeroizing allocator is the key trick for Rust. `String` and `Vec` growth reallocates and leaves old copies in freed heap where `zeroize` cannot reach them. A global allocator that zeroes every block before freeing it closes that gap for the whole program, including inside `pulldown-cmark`. The cost is negligible for a notes app.
