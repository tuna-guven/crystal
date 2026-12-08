//! Crystal: an encrypted Markdown vault in a terminal shell.
//!
//! See the book in docs/ (docs/SUMMARY.md) for the architecture and threat
//! model. The whole program lives in this library; src/main.rs only calls
//! [`run`]. The library exists so the fuzz targets (fuzz/) can reach the
//! parsers; it exports nothing else, so every module stays private and
//! dead code is still reported.
//!
//! Every module sits in one of these folders, in reading order for an
//! audit (docs/design/auditing.md); each folder's `mod.rs` says what its
//! layer trusts and keeps:
//!
//! 1. `startup`: the program's order, from the first line to the session;
//! 2. `os`: hardening, the sandbox and the terminal;
//! 3. `storage`: the crypto boundary (`crypto`) and the files (`vault`);
//! 4. `notes`: the unlocked vault in memory and its one save;
//! 5. `md`: untrusted note text to text safe for the screen;
//! 6. `ui`: the grid every drawn text passes through, and the backend;
//! 7. `screens`: the shell, the editor, the viewer and the session loop;
//! 8. `checks`: property tests and fuzz entry points, never in a release.

// The real program has no unsafe code, and nothing can switch this off.
#![cfg_attr(not(test), forbid(unsafe_code))]
// Test builds only: still an error by default, but a #[cfg(test)] function
// that checks memory (zeroization) may allow it, with a SAFETY comment.
#![cfg_attr(test, deny(unsafe_code))]

/// Tests and fuzz entry points, never in a release build.
#[cfg(any(test, fuzzing))]
mod checks;
mod md;
mod notes;
mod os;
mod screens;
mod startup;
mod storage;
mod ui;

/// The fuzz targets' entry points; only in cargo-fuzz builds (fuzz/).
#[cfg(fuzzing)]
pub use checks::fuzz;

use os::harden;
use std::error::Error;
use std::process::ExitCode;

/// The program: startup (docs/design/startup.md), then the session.
/// Called by src/main.rs, and by nothing else.
pub fn run() -> ExitCode {
    harden::install_panic_hook();
    match startup::startup() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            print_error(&*e);
            ExitCode::FAILURE
        }
    }
}

/// One of the two places allowed to write to stderr (clippy.toml); the
/// other is the panic hook. Error types hold only fixed text and errnos.
#[expect(clippy::disallowed_macros, reason = "the single error line")]
fn print_error(e: &dyn Error) {
    eprintln!("crystal: {e}");
}
