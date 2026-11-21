//! Settings (decision 0078): kept in memory only, so every unlock starts
//! from the defaults; they will move inside `vault.age`. None may loosen
//! security.

use crate::ui::layout::Rect;

/// The setting's name, as `set` takes and shows it.
pub const READABLE: &str = "readable_line_length";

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
    /// `set NAME VALUE`: changes the setting or says why not, in fixed
    /// text that never repeats what was typed.
    pub fn set(&mut self, name: &str, value: &str) -> Result<(), &'static str> {
        if name != READABLE {
            return Err("no such setting (set alone lists them)");
        }
        self.readable = match value {
            "off" => None,
            _ => Some(
                value
                    .parse::<u16>()
                    .ok()
                    .filter(|n| (READABLE_MIN..=READABLE_MAX).contains(n))
                    .ok_or("readable_line_length takes 105 to 305 columns, or off")?,
            ),
        };
        Ok(())
    }

    /// Each setting as `set` shows it: `readable_line_length 105`.
    pub fn shown(self) -> Vec<String> {
        let value = self.readable.map_or("off".to_owned(), |n| n.to_string());
        vec![format!("{READABLE} {value}")]
    }

    /// The part of `area` the text and its `gutter` (the columns left of
    /// it) go in: the text at most the readable line length; all of
    /// `area` when that is off or `area` is not wider. Placed so the text
    /// is centered, the gutter in the left margin; no section is indented
    /// in it, so headings and their text start at its left edge.
    pub fn readable_column(self, area: Rect, gutter: u16) -> Rect {
        let Some(columns) = self.readable else {
            return area;
        };
        let width = columns.saturating_add(gutter).min(area.width);
        let before = gutter.min(width);
        let text = area.centered(width - before);
        // Left of the text: its gutter, inside `area`.
        let x = text.x.saturating_sub(before).max(area.x);
        let x = x.min(area.right() - width);
        Rect::new(x, area.y, width, area.height)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn default_is_105_centered() {
        let s = Settings::default();
        assert_eq!(s.readable, Some(105));
        let n = s.readable.unwrap_or(0);
        assert!((READABLE_MIN..=READABLE_MAX).contains(&n));
        // 105 columns of text after a 2-column gutter: the text from 51
        // to 156, 51 columns blank on each side.
        let wide = Rect::new(0, 1, 207, 20);
        assert_eq!(s.readable_column(wide, 2), Rect::new(49, 1, 107, 20));
        // A narrower terminal keeps its full width.
        let narrow = Rect::new(0, 1, 90, 20);
        assert_eq!(s.readable_column(narrow, 2), narrow);
        // Barely wider: the column stays inside, at the left edge.
        let tight = Rect::new(0, 1, 108, 20);
        assert_eq!(s.readable_column(tight, 2), Rect::new(0, 1, 107, 20));
    }

    proptest! {
        /// The column stays inside the area, as wide as the text and the
        /// gutter (or the area); unless it had to stop at the area's edge,
        /// the text's margins differ by at most one column.
        #[test]
        fn the_text_is_centered(
            x in 0u16..50,
            w in 0u16..400,
            columns in READABLE_MIN..=READABLE_MAX,
            gutter in 0u16..4,
        ) {
            let area = Rect::new(x, 0, w, 5);
            let s = Settings { readable: Some(columns) };
            let c = s.readable_column(area, gutter);
            prop_assert!(c.x >= area.x && c.right() <= area.right());
            prop_assert_eq!(c.width, (columns + gutter).min(area.width));
            let left = c.x + gutter - area.x;
            let right = area.right() - c.right();
            let stopped = c.x == area.x || c.right() == area.right();
            prop_assert!(stopped || right == left || right == left + 1);
        }
    }

    #[test]
    fn set_checks_name_and_value() {
        let mut s = Settings::default();
        assert_eq!(s.shown(), ["readable_line_length 105"]);
        assert_eq!(s.set(READABLE, "140"), Ok(()));
        assert_eq!(s.readable, Some(140));
        assert_eq!(s.set(READABLE, "off"), Ok(()));
        assert_eq!(
            (s.readable, s.shown()),
            (None, vec!["readable_line_length off".to_owned()])
        );
        assert_eq!(s.set(READABLE, "305"), Ok(()));
        // Refused: the value stays as it was.
        for bad in [
            "104", "306", "0", "-1", "80%", "", " 140", "OFF", "1e2", "99999999",
        ] {
            assert!(s.set(READABLE, bad).is_err(), "{bad:?}");
        }
        assert!(s.set("readable", "140").is_err());
        assert_eq!(s.readable, Some(305));
        // The messages are fixed: nothing typed comes back.
        assert!(!s.set("secret", "x").unwrap_err().contains("secret"));
    }

    #[test]
    fn off_is_the_full_width() {
        let s = Settings { readable: None };
        let wide = Rect::new(0, 1, 300, 20);
        assert_eq!(s.readable_column(wide, 2), wide);
    }
}
