//! What the user sees. Every screen but `app` is terminal-free: keys and
//! mouse reports go in, rows of a grid come out, so each is tested
//! without a terminal; `app` alone waits on the terminal and draws.
//!
//! - `app`: the unlocked session's loop, which hands the screen from one
//!   screen to the next, saves through `notes::session` and locks;
//! - `shell`: the prompt, the scrollback and the keys parser, which reads
//!   the terminal's bytes, pastes included (a trust boundary);
//!   `commands`: the shell's vault commands;
//! - `search_panel`: the search panel below the shell;
//! - `editor`: the modeless editor and its live mode (decision 0045);
//! - `pager`: the viewer, a rendered note (decision 0033).
//!
//! Note text reaches the terminal from here only through `md` and the
//! `ui` grid; scrollback, history, the line being typed, fields and the
//! editor's text are zeroizing and dropped on lock.

pub mod app;
pub mod commands;
pub mod editor;
pub mod pager;
pub mod search_panel;
pub mod shell;
