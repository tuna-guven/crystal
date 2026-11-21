//! Settings (decision 0078): kept in memory only, so every unlock starts
//! from the defaults; they will move inside `vault.age`. None may loosen
//! security.

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "used by the viewer, live mode and `set` (RL3 to RL5)"
    )
)]

use crate::ui::layout::Rect;

/// The narrowest and widest readable line length, in columns.
pub const READABLE_MIN: u16 = 105;
pub const READABLE_MAX: u16 = 305;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Settings {
    /// The widest the viewer's and live mode's text gets, centered;
    /// `None` is off (the full width). Within `READABLE_MIN..=READABLE_MAX`.
    pub readable: Option<u16>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            readable: Some(READABLE_MIN),
        }
    }
}

impl Settings {
    /// The part of `area` the text goes in: its middle columns, at most
    /// the readable line length, or all of it when that is off.
    pub fn readable_column(self, area: Rect) -> Rect {
        match self.readable {
            Some(columns) => area.centered(columns),
            None => area,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_105_centered() {
        let s = Settings::default();
        assert_eq!(s.readable, Some(105));
        let n = s.readable.unwrap_or(0);
        assert!((READABLE_MIN..=READABLE_MAX).contains(&n));
        assert_eq!(
            s.readable_column(Rect::new(0, 1, 205, 20)),
            Rect::new(50, 1, 105, 20)
        );
        // A narrower terminal keeps its full width.
        let narrow = Rect::new(0, 1, 90, 20);
        assert_eq!(s.readable_column(narrow), narrow);
    }

    #[test]
    fn off_is_the_full_width() {
        let s = Settings { readable: None };
        let wide = Rect::new(0, 1, 300, 20);
        assert_eq!(s.readable_column(wide), wide);
    }
}
