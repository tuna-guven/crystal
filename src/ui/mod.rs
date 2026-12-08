//! Drawing, shared by every screen. Note text reaches the terminal only
//! through here (the prompts and the lock screen write fixed text of
//! their own):
//!
//! - `grid`: one grapheme per cell; text enters only through `put_str`,
//!   which turns a control or BiDi character into `?`, so no byte of a
//!   note can become an escape sequence; wiped on drop;
//! - `frame`: Crystal's own backend, the bytes that turn one grid into the
//!   next; `screen`: the two grids and the one write to the terminal;
//! - `layout` (rectangles), `wrap` (word wrap), `widgets` (the status line
//!   and the scrollbar), `clipboard` (Crystal's own, never the system's).

pub mod clipboard;
pub mod frame;
pub mod grid;
pub mod layout;
pub mod screen;
pub mod widgets;
pub mod wrap;
