//! Links in the viewer: selecting the next or previous one, following it
//! (a note, a heading, a `^block`), going back through the history, and
//! the mouse (decision 0076: a click follows or folds, never opens a web
//! link itself).

use zeroize::Zeroizing;

use super::*;
use crate::md::render::LinkTarget;
use crate::notes::index::{Form, Fragment, Notes};
use crate::screens::shell::keys::MouseEvent;
use crate::ui::widgets::Hit;

impl Pager {
    /// n: the next link (the first at or after the top row if none is
    /// selected); N: the previous one (the last at or before the bottom
    /// row). The screen scrolls to show it.
    pub(super) fn select(&mut self, forward: bool) {
        let Some(page) = &self.page else { return };
        let count = page.link_count();
        if count == 0 {
            self.notice = Some("This note has no [[links]].");
            return;
        }
        let bottom = self.on_screen().last().unwrap_or(self.scroll);
        let next = match (self.selected, forward) {
            (Some(i), true) => (i + 1) % count,
            (Some(i), false) => (i + count - 1) % count,
            (None, true) => (0..count)
                .find(|&i| page.link_line(i).is_some_and(|l| l >= self.scroll))
                .unwrap_or(0),
            (None, false) => (0..count)
                .rev()
                .find(|&i| page.link_line(i).is_some_and(|l| l <= bottom))
                .unwrap_or(count - 1),
        };
        self.selected = Some(next);
        if let Some(line) = page.link_line(next) {
            self.unfold_to(line);
            self.show_line(line);
        }
    }

    /// Enter: follow the selected link, or say why it leads nowhere.
    pub(super) fn follow(&mut self, notes: &Notes) {
        let (Some(page), Some(selected)) = (&self.page, self.selected) else {
            self.notice = Some("Select a link with n first.");
            return;
        };
        // A hidden secret's line: the secret shown, in place (MD11).
        if let Some(n) = page.link_secret(selected) {
            self.secrets.push(n);
            self.stale = true;
            return;
        }
        // A footnote's number: to its definition, or back to the first
        // reference, on this page; Backspace returns (MD5).
        if let Some(jump) = page.footnote_jump(selected) {
            match jump {
                Some(line) => {
                    self.history.push((self.note, Spot::Scroll(self.scroll)));
                    self.selected = None;
                    self.unfold_to(line);
                    self.scroll = line;
                }
                None => self.notice = Some("That footnote is not on the page."),
            }
            return;
        }
        let target = Zeroizing::new(page.link_target(selected).to_owned());
        let form = if page.link_markdown(selected) {
            Form::Markdown
        } else {
            Form::Wiki
        };
        match notes.resolve_as(self.note, &target, form) {
            Ok((note, fragment)) => {
                let jump = fragment.map(|f| match f {
                    Fragment::Heading(h) => Jump::Heading(Zeroizing::new(h.to_owned())),
                    Fragment::Block(id) => Jump::Block(Zeroizing::new(id.to_owned())),
                });
                self.go(note, jump);
            }
            Err(why) => self.notice = Some(why.describe()),
        }
    }

    /// Opens `note` (or jumps within this one), remembering where we were.
    pub(super) fn go(&mut self, note: usize, jump: Option<Jump>) {
        if note != self.note {
            self.history.push((self.note, Spot::Scroll(self.scroll)));
            self.note = note;
            self.page = None;
            self.scroll = 0;
            self.folded.clear();
            self.runs.clear();
            self.secrets.clear();
        }
        self.selected = None;
        self.jump = jump;
    }

    pub(super) fn back(&mut self) {
        match self.history.pop() {
            Some((note, spot)) => {
                self.note = note;
                self.page = None;
                self.folded.clear();
                self.runs.clear();
                self.secrets.clear();
                self.selected = None;
                (self.scroll, self.jump) = match spot {
                    Spot::Scroll(scroll) => (scroll, None),
                    Spot::Line(line) => (0, Some(Jump::Line(line as usize, 0))),
                };
            }
            None => self.notice = Some("This is the first note you opened."),
        }
    }

    /// A mouse report (decision 0076), at a cell counted from 0: moving
    /// over a heading's row shows its marker, a press on the row folds or
    /// unfolds its section (a link in it excepted), a press on a `[[link]]` follows it as Enter
    /// does (on a web link it says to Ctrl+click), the wheel scrolls
    /// `WHEEL_ROWS`. On the scrollbar, a press on an arrow scrolls as the
    /// wheel, on the track a screen, and a press on the thumb holds it
    /// until the release: a drag moves the page with it. Anything else
    /// does nothing. A press, like a key, clears the notice.
    pub(super) fn mouse(
        &mut self,
        event: MouseEvent,
        column: u16,
        row: u16,
        notes: &Notes,
    ) -> PagerAction {
        // On a heading's row (its marker or its text): its section.
        let heading = row
            .checked_sub(self.top_row)
            .and_then(|at| self.drawn.get(usize::from(at)))
            .and_then(|&line| {
                let page = self.page.as_ref()?;
                page.sections().iter().position(|s| s.line == line)
            })
            .filter(|_| self.backlinks.is_none());
        let hit = self.bar.and_then(|bar| bar.hit(column, row));
        match event {
            MouseEvent::Move => self.hover = heading.map(|_| row),
            MouseEvent::Press if hit.is_some() => {
                self.notice = None;
                self.web = None;
                // Only a press on the thumb holds it.
                self.grab = None;
                match hit {
                    Some(Hit::Up | Hit::Down) => {
                        self.scroll_by(WHEEL_ROWS, hit == Some(Hit::Down));
                    }
                    Some(Hit::PageUp | Hit::PageDown) => {
                        self.scroll_by(self.rows, hit == Some(Hit::PageDown));
                    }
                    Some(Hit::Thumb(grab)) => self.grab = Some(grab),
                    None => {}
                }
            }
            MouseEvent::Drag => {
                if let (Some(grab), Some(bar)) = (self.grab, self.bar) {
                    self.scroll_to_index(bar.first_at(row, grab));
                }
            }
            MouseEvent::Release => self.grab = None,
            MouseEvent::Press => {
                self.grab = None;
                self.notice = None;
                self.web = None;
                let link = self
                    .clickable
                    .iter()
                    .find(|c| c.y == row && c.x <= column && column - c.x < c.columns)
                    .map(|c| c.target)
                    .filter(|_| self.backlinks.is_none());
                // A link in a heading takes the click on its own cells.
                match (link, heading) {
                    (Some(LinkTarget::Note(link)), _) => {
                        self.selected = Some(link);
                        self.follow(notes);
                    }
                    (Some(LinkTarget::Web(url)), _) => {
                        let url = self.page.as_ref().and_then(|p| p.url(url));
                        self.web = url.map(|u| Zeroizing::new(u.to_owned()));
                        self.notice = Some(WEB_LINK);
                    }
                    (None, Some(i)) => self.toggle(i),
                    (None, None) => {}
                }
            }
            MouseEvent::WheelUp | MouseEvent::WheelDown if self.backlinks.is_none() => {
                self.scroll_by(WHEEL_ROWS, event == MouseEvent::WheelDown);
            }
            _ => {}
        }
        PagerAction::Stay
    }
}
