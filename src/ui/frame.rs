//! Crystal's own terminal backend (decision 0031): turns the
//! difference between two grids into the bytes that update the screen.
//!
//! - Only cells that changed are written (`Grid::diff`).
//! - Every cell's symbol is checked once more right before it is written.
//!   `Grid::put_str` already replaces forbidden characters, so this is a
//!   last line of defence: a symbol with a control or BiDi character is
//!   drawn as `?`, padded to the cell's width.
//! - Output goes through one fixed-size chunk that is wiped after every
//!   flush: frames hold note text, and a growing `Vec` would leave unwiped
//!   copies behind on every reallocation.
//! - The only sequences Crystal writes itself are cursor moves (CUP) and
//!   styles (SGR), built from numbers, and hyperlinks (OSC 8,
//!   decision 0054): a link's target is written
//!   only if `md::link::clickable` accepts it, checked again here; it is
//!   printable ASCII without ESC or BEL, so it cannot end or extend the
//!   sequence. A link is opened where its cells start and closed where
//!   they end, and always before the frame ends.
//! - On a light terminal background (decision 0079) the few fixed 256
//!   colors, chosen for dark ones, are swapped for light ones as they are
//!   written (`for_light`); the grids keep the dark ones.

use std::io::{self, Write};

use zeroize::{Zeroize, Zeroizing};

use super::grid::{Color, Grid, Mods, REPLACEMENT, Style, is_forbidden};
use crate::md::link::clickable;

/// Bytes buffered before a write to the terminal.
const CHUNK: usize = 4096;

/// All attributes off, default colors.
const RESET_STYLE: &[u8] = b"\x1b[0m";

/// Starts a hyperlink (OSC 8, no parameters): the target, then `LINK_END`.
const LINK_START: &[u8] = b"\x1b]8;;";
/// Ends the OSC 8 sequence (ST).
const LINK_END: &[u8] = b"\x1b\\";

/// Buffers terminal output in one fixed, zeroizing chunk and hands it to
/// `out` when full and at `flush`. It never allocates.
pub struct FrameWriter<W: Write> {
    out: W,
    chunk: Zeroizing<[u8; CHUNK]>,
    len: usize,
    /// The terminal's background is light: colors go through `for_light`.
    light: bool,
}

impl<W: Write> FrameWriter<W> {
    pub fn new(out: W) -> Self {
        Self {
            out,
            chunk: Zeroizing::new([0; CHUNK]),
            len: 0,
            light: false,
        }
    }

    /// Writes colors for a light background (decision 0079).
    pub fn light(mut self, light: bool) -> Self {
        self.light = light;
        self
    }

    /// Writes the buffered bytes to `out` and wipes them, also when the
    /// write fails.
    fn drain(&mut self) -> io::Result<()> {
        let result = self.out.write_all(&self.chunk[..self.len]);
        self.chunk[..self.len].zeroize();
        self.len = 0;
        result
    }
}

impl<W: Write> Write for FrameWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.len == CHUNK {
            self.drain()?;
        }
        let n = bytes.len().min(CHUNK - self.len);
        self.chunk[self.len..self.len + n].copy_from_slice(&bytes[..n]);
        self.len += n;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.drain()?;
        self.out.flush()
    }
}

impl<W: Write> Drop for FrameWriter<W> {
    fn drop(&mut self) {
        self.chunk.zeroize();
    }
}

/// Writes the changes from `shown` (what the terminal shows) to `next`
/// and flushes them. Grids of different sizes are written whole. The
/// style is reset at the end, so later output (a prompt) starts plain.
pub fn draw<W: Write>(shown: &Grid, next: &Grid, out: &mut FrameWriter<W>) -> io::Result<()> {
    let right = next.width();
    // Where the terminal's cursor is, if known; unknown at the start and
    // after the last column (terminals differ on the pending wrap).
    let mut cursor: Option<(u16, u16)> = None;
    out.write_all(RESET_STYLE)?;
    let mut style = Style::PLAIN;
    // The link open on the terminal, by target.
    let mut open: Option<&str> = None;
    for (x, y, cell) in next.diff(shown) {
        if cursor != Some((x, y)) {
            // CUP is 1-based.
            write!(out, "\x1b[{};{}H", u32::from(y) + 1, u32::from(x) + 1)?;
        }
        let link = next.link_target(cell.link()).filter(|t| clickable(t));
        if link != open {
            if open.is_some() {
                write_link(out, "")?;
            }
            if let Some(target) = link {
                write_link(out, target)?;
            }
            open = link;
        }
        if cell.style() != style {
            style = cell.style();
            write_style(out, style)?;
        }
        let symbol = cell.symbol();
        if symbol.contains(is_forbidden) {
            out.write_all(REPLACEMENT.as_bytes())?;
            for _ in 1..cell.width() {
                out.write_all(b" ")?;
            }
        } else {
            out.write_all(symbol.as_bytes())?;
        }
        let next_x = x.saturating_add(u16::from(cell.width()));
        cursor = (next_x < right).then_some((next_x, y));
    }
    if open.is_some() {
        write_link(out, "")?;
    }
    out.write_all(RESET_STYLE)?;
    out.flush()
}

/// One OSC 8 sequence: opens a link to `target`, or closes the open one
/// when `target` is empty. `target` is empty or `clickable`.
fn write_link<W: Write>(out: &mut FrameWriter<W>, target: &str) -> io::Result<()> {
    out.write_all(LINK_START)?;
    out.write_all(target.as_bytes())?;
    out.write_all(LINK_END)
}

/// One SGR sequence: reset, then the attributes, then the colors.
fn write_style<W: Write>(out: &mut FrameWriter<W>, style: Style) -> io::Result<()> {
    const MODS: [(Mods, &[u8]); 6] = [
        (Mods::BOLD, b";1"),
        (Mods::DIM, b";2"),
        (Mods::ITALIC, b";3"),
        (Mods::UNDERLINED, b";4"),
        (Mods::REVERSED, b";7"),
        (Mods::CROSSED_OUT, b";9"),
    ];
    out.write_all(b"\x1b[0")?;
    for (mods, code) in MODS {
        if style.mods.contains(mods) {
            out.write_all(code)?;
        }
    }
    let (fg, bg) = match out.light {
        true => (for_light(style.fg), for_light(style.bg)),
        false => (style.fg, style.bg),
    };
    write_color(out, fg, 0)?;
    write_color(out, bg, 10)?;
    out.write_all(b"m")
}

/// A fixed color for a dark background, as on a light one (decision
/// 0079), each the nearest of the 256: the code and list box's dark gray
/// 236 becomes light yellow 230 (code text is the terminal's own yellow,
/// dark in light themes), the foreground 255 dark gray 235, the selection 60
/// lavender 189, the quote bar's comment 61 olive 101, the heading
/// marker's orange 215 dark orange 130, the highlight's olive 58 light
/// orange 222. A callout's tint (`md::callout`, CB2) becomes a pale shade
/// of its color, none the selection's, code's or a highlight's: blue 17
/// light blue 153, cyan 23 195, green 22 194, yellow 94 229, orange 130
/// 223, red 52 224, purple 53 225, gray 237 254. The terminal's own
/// colors already follow its theme.
fn for_light(color: Color) -> Color {
    match color {
        Color::Indexed(236) => Color::Indexed(230),
        Color::Indexed(255) => Color::Indexed(235),
        Color::Indexed(60) => Color::Indexed(189),
        Color::Indexed(61) => Color::Indexed(101),
        Color::Indexed(215) => Color::Indexed(130),
        Color::Indexed(58) => Color::Indexed(222),
        Color::Indexed(17) => Color::Indexed(153),
        Color::Indexed(23) => Color::Indexed(195),
        Color::Indexed(22) => Color::Indexed(194),
        Color::Indexed(94) => Color::Indexed(229),
        Color::Indexed(130) => Color::Indexed(223),
        Color::Indexed(52) => Color::Indexed(224),
        Color::Indexed(53) => Color::Indexed(225),
        Color::Indexed(237) => Color::Indexed(254),
        other => other,
    }
}

/// `;N` for a color, nothing for the default (already set by the reset).
/// `layer` is 0 for the foreground, 10 for the background.
fn write_color<W: Write>(out: &mut FrameWriter<W>, color: Color, layer: u8) -> io::Result<()> {
    let code = match color {
        Color::Default => return Ok(()),
        Color::Indexed(index) => return write!(out, ";{};5;{index}", 38 + layer),
        Color::Red => 31,
        Color::Green => 32,
        Color::Yellow => 33,
        Color::Blue => 34,
        Color::Magenta => 35,
        Color::Cyan => 36,
    };
    write!(out, ";{}", code + layer)
}

#[cfg(test)]
mod tests;
