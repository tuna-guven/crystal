//! Live mode's look of one frame (step RF3): which bytes of the note are
//! drawn as written, which are hidden or replaced, which lines get no row,
//! which rows are drawn that the note has no line for, and which tables
//! are boxed. `View::draw` makes a new `Look` on every frame from
//! `live::parse`; nothing in it outlives the frame but the folds the view
//! keeps by offset (`View::folds`), which `Look::new` checks and prunes.
//!
//! The rule all of it serves: the cursor is never hidden. Whatever the
//! cursor is in or beside is drawn as written, so it can be seen and
//! edited; only text away from the cursor is styled, folded, skipped or
//! boxed. A selection is the exception: while there is one, nothing is
//! drawn as written (step S2), as in Claude Code, so the cursor at its end
//! may be on hidden markup. A boxed table is the one exception
//! (step TB1): it stays boxed with the cursor in a cell's text, which the
//! box draws, and is drawn as written with the cursor anywhere else in it. Each step of `Look::new` applies the
//! rule to one kind of thing.
//!
//! Not live, the look is `Look::default()`: everything empty, so every
//! grapheme is drawn as written, with no prefix and no drawn rows.

use std::ops::Range;

use super::fold::{Fold, folds};
use super::glyph::width_at;
use super::rows::RowStart;
use super::table::{Boxed, tables};
use crate::md::render::CODE;
use crate::screens::editor::live::layout::{Layout, Piece};
use crate::screens::editor::live::{Link, Parsed, Run, Show};
use crate::ui::grid::{Color, Style, display_width};
mod steps;

use steps::{
    Secret, by_line, covered, gaps, meets, merged, merged_ranges, overlaps, reveal, revealed,
    run_at, secrets, skipped, within,
};

/// How live mode draws the text (steps LE1 to LE7, LR1, LI2): the runs
/// and the line layout of the last frame (`live::parse`), the bytes drawn
/// as written (sorted, merged) and the lines' leading markup hidden behind
/// their prefix (sorted). Not live: all empty, so every grapheme is drawn
/// as written, with no prefix.
#[derive(Default)]
pub struct Look {
    pub runs: Vec<Run>,
    raw: Vec<Range<usize>>,
    hidden: Vec<Range<usize>>,
    pub layout: Layout,
    /// The folded sections (step LF1), in order.
    folds: Vec<Fold>,
    /// The links a click follows (step LF3), in order.
    links: Vec<Link>,
    /// Whole lines not drawn while not edited, as the viewer gives them
    /// no row (step LV1): fences and Setext underlines. Sorted, each
    /// from a line's start to the next line's.
    skips: Vec<Range<usize>>,
    /// The rows drawn before a line that the note has no line for (steps
    /// LV2, LT2, LW1), sorted by that line (a line drawn, past any
    /// skipped ones; the text's end after the last line), each line's in
    /// order: a table's bottom border, the viewer's blank row, a table's
    /// top or inner border.
    drawn: Vec<(usize, Vec<Drawn>)>,
    /// The boxed tables' lines, sorted (step LW2).
    pub boxed: Vec<Boxed>,
    /// Code blocks and inline code, sorted (`Parsed::code`).
    code: Vec<Range<usize>>,
    /// The hidden `[!secret]` callouts (MD11), in order, and their
    /// bodies merged.
    secrets: Vec<Secret>,
    bodies: Vec<Range<usize>>,
    /// For the row walk's searches (MD22): what the folds hide, merged;
    /// each fold's hidden lines' start and end, and its heading line's
    /// end, sorted.
    folded: Vec<Range<usize>>,
    fold_starts: Vec<(usize, usize)>,
    heading_ends: Vec<usize>,
}

/// A row the note has no line for (steps LV2, LT2, LW1).
#[derive(Clone)]
pub enum Drawn {
    /// The viewer's blank row between two blocks.
    Gap,
    /// A table's border: pieces of `Layout::pieces`, its prefix first.
    Pieces(Range<u32>),
    /// Row `row` (from 1) of the boxed table line `boxed` (an index of
    /// `Look::boxed`), whose cells wrap (step LW3).
    Cells { boxed: usize, row: usize },
}

/// What is drawn left of a row's text in live mode.
pub struct Prefix<'a> {
    /// Spaces first: the section's indent before a line whose markup is
    /// drawn as written.
    pub spaces: u16,
    pub pieces: &'a [Piece],
    /// A code line: its block's widest line, for the gray box.
    pub code: Option<u16>,
    /// A callout's line: its tint, for the row's text and the rest of
    /// the row (`Line::fill`, CB6).
    pub fill: Option<Color>,
}

impl Prefix<'_> {
    const NONE: Prefix<'static> = Prefix {
        spaces: 0,
        pieces: &[],
        code: None,
        fill: None,
    };

    pub fn width(&self) -> usize {
        usize::from(self.spaces)
            + self
                .pieces
                .iter()
                .map(|(s, _)| display_width(s))
                .sum::<usize>()
    }
}

/// Where the cursor and the selection are: what `Look::new`'s steps
/// draw as written, so it is never hidden.
#[derive(Clone, Copy)]
pub struct Editing<'a> {
    pub cursor: usize,
    pub selection: &'a Range<usize>,
}

impl Editing<'_> {
    /// Whether the selection overlaps `r`.
    pub fn selects(&self, r: &Range<usize>) -> bool {
        self.selection.start < r.end && r.start < self.selection.end
    }

    /// Whether the cursor is on the lines from `start` to `end` (their
    /// last line break), or a selection overlaps them.
    pub fn on_lines(&self, start: usize, end: usize) -> bool {
        (start..=end).contains(&self.cursor)
            || (!self.selection.is_empty()
                && self.selection.start <= end
                && start < self.selection.end)
    }
}

/// What hides lines from the row walk: the skipped lines (`skipped`) and
/// the folded sections (`folds`). A drawn row (a blank row, a border)
/// goes before the line that is drawn, never into a fold.
pub struct Hiding<'a> {
    skips: &'a [Range<usize>],
    /// What the folds hide, merged, and where each fold's hidden lines
    /// end, sorted (MD22: a search, not a scan of every fold).
    folded: &'a [Range<usize>],
    fold_ends: &'a [usize],
    /// The hidden secrets' bodies (MD11), merged: no drawn row, no boxed
    /// table.
    secrets: &'a [Range<usize>],
}

/// The skipped lines starting at `at`, if any. A search: skips are one
/// per line, in order (`steps::skipped`); a scan per line would make
/// walking every row (the scrollbar's measure) take the lines times the
/// fences.
fn skip_from(skips: &[Range<usize>], at: usize) -> Option<&Range<usize>> {
    let i = skips.partition_point(|r| r.start < at);
    skips.get(i).filter(|r| r.start == at)
}

impl Hiding<'_> {
    /// The first line drawn from `at` on: past any skipped lines (a fence)
    /// starting there.
    pub fn past_skipped(&self, mut at: usize) -> usize {
        while let Some(skip) = skip_from(self.skips, at) {
            at = skip.end;
        }
        at
    }

    /// Whether a drawn row may go before `at`: not in a fold, nor right
    /// after one (the viewer's fold hides the blank row before the next
    /// heading too).
    pub fn open(&self, at: usize) -> bool {
        !within(self.folded, at)
            && self.fold_ends.binary_search(&at).is_err()
            && !within(self.secrets, at)
    }
}

/// The order of the drawn rows before one line (`by_line`): a wrapped
/// table row's further rows, a table's bottom border, the viewer's blank
/// row, a table's top or inner border.
pub const CONTINUED: u8 = 0;
pub const BOTTOM: u8 = 1;
pub const GAP: u8 = 2;
pub const BORDER: u8 = 3;

impl Look {
    /// Live mode's look of `parsed` with the cursor at `cursor` and the
    /// selection `selection`, for a screen `width` columns wide; `kept` is
    /// the view's folds, pruned here.
    ///
    /// Made in steps, each a function, in the order each needs the ones
    /// before: what is drawn as written (`reveal`), the folds
    /// (`fold::folds`), the lines with no row (`skipped`, which needs what
    /// is revealed: a code block's fence under the cursor keeps its row),
    /// the viewer's blank rows (`gaps`) and the boxed tables
    /// (`table::tables`), which both need the lines hidden, and last the
    /// links a click follows.
    pub fn new(
        parsed: &Parsed,
        text: &str,
        cursor: usize,
        selection: &Range<usize>,
        kept: &mut Vec<usize>,
        width: usize,
    ) -> Self {
        let editing = Editing { cursor, selection };
        let (raw, mut hidden) = reveal(parsed, editing);
        // A hidden secret's first line is its fixed line, markup and all;
        // the rest is folded behind it, with no ` …`; a fence first is
        // drawn, as the fixed line (MD11).
        let secrets = secrets(&parsed.layout, text, editing);
        let covers = merged_ranges(secrets.iter().map(|s| s.cover.clone()));
        hidden.retain(|m| !within(&covers, m.start));
        let mut folds = folds(kept, &parsed.layout, text, editing);
        for secret in &secrets {
            let next = text[secret.cover.end..]
                .find('\n')
                .map_or(text.len(), |i| secret.cover.end + i + 1);
            let rest = next..secret.body.end;
            if !rest.is_empty() {
                folds.push(Fold {
                    heading: secret.cover.start,
                    end: usize::MAX,
                    hidden: rest,
                });
            }
        }
        let mut drawn_raw = raw.clone();
        drawn_raw.extend(secrets.iter().map(|s| s.cover.clone()));
        let skips = skipped(&parsed.layout, text, &merged(drawn_raw));
        let bodies = merged_ranges(secrets.iter().map(|s| s.body.clone()));
        let folded = merged_ranges(folds.iter().map(|f| f.hidden.clone()));
        let mut fold_ends: Vec<usize> = folds.iter().map(|f| f.hidden.end).collect();
        fold_ends.sort_unstable();
        let mut fold_starts: Vec<(usize, usize)> = folds
            .iter()
            .map(|f| (f.hidden.start, f.hidden.end))
            .collect();
        fold_starts.sort_unstable();
        // Folds starting on the same line (a folded callout first in a
        // secret's body): the longest hides.
        fold_starts.dedup_by(|later, first| {
            let same = later.0 == first.0;
            if same {
                first.1 = first.1.max(later.1);
            }
            same
        });
        let mut heading_ends: Vec<usize> = folds.iter().map(|f| f.end).collect();
        heading_ends.sort_unstable();
        let hiding = Hiding {
            skips: &skips,
            folded: &folded,
            fold_ends: &fold_ends,
            secrets: &bodies,
        };
        let mut drawn = gaps(&parsed.layout, text, &hiding);
        // Copies: the parse is the editor's, kept for the next key (step
        // PT8); the boxed tables add their pieces to this one.
        let mut layout = parsed.layout.clone();
        let runs = covered(revealed(parsed.runs.clone(), &raw), &secrets);
        let boxed = tables(
            &mut layout,
            &runs,
            text,
            editing,
            width,
            &hiding,
            &mut drawn,
        );
        // A link drawn as written is being edited: a click there places
        // the cursor.
        let links = parsed
            .links
            .iter()
            .filter(|link| !overlaps(&raw, &link.range))
            .filter(|link| !meets(&bodies, &link.range))
            .cloned()
            .collect();
        Self {
            runs,
            raw,
            hidden,
            layout,
            folds,
            folded,
            fold_starts,
            heading_ends,
            links,
            skips,
            drawn: by_line(drawn),
            boxed,
            code: parsed.code.clone(),
            secrets,
            bodies,
        }
    }

    /// Where the next row starts after a line break that ends at `at`:
    /// past any folded section and skipped lines; `None` past the text.
    /// The text's end after a line break is the empty last line, drawn
    /// unless skipped; after a fold reaching it, it is the fold's.
    pub fn next_row(&self, mut at: usize, text: &str) -> Option<RowStart> {
        let len = text.len();
        let mut folded = false;
        loop {
            if let Some(end) = self.skip(at) {
                at = end;
                folded = true;
            } else if let Some(range) = skip_from(&self.skips, at) {
                at = range.end;
                folded = false;
            } else {
                break;
            }
        }
        let gone = at >= len && (folded || !text.ends_with('\n'));
        // The rows before the line first, if it has any; a table's bottom
        // border comes even after the last line.
        let first = self.first_row(at);
        (!gone || first.is_drawn()).then_some(first)
    }

    /// The first row of the line at `line`: the first drawn row before
    /// it, or the line itself.
    pub fn first_row(&self, line: usize) -> RowStart {
        if self.before(line).is_empty() {
            RowStart::text(line)
        } else {
            RowStart::drawn(line)
        }
    }

    /// The drawn rows before the line at `line`, in order.
    fn before(&self, line: usize) -> &[Drawn] {
        match self.drawn.binary_search_by_key(&line, |(l, _)| *l) {
            Ok(i) => &self.drawn[i].1,
            Err(_) => &[],
        }
    }

    /// The drawn row the row start `at` is, if it is one and still there.
    pub fn drawn_row(&self, at: RowStart) -> Option<&Drawn> {
        self.before(at.line()).get(at.ordinal()?)
    }

    /// The drawn row after the drawn row `at`, before the same line.
    pub fn next_drawn(&self, at: RowStart) -> Option<RowStart> {
        let next = at.next_drawn();
        self.drawn_row(next).is_some().then_some(next)
    }

    /// A drawn row's pieces (a table's border); none for a blank row.
    pub fn pieces(&self, at: RowStart) -> &[Piece] {
        match self.drawn_row(at) {
            Some(Drawn::Pieces(range)) => self.layout.prefix(range),
            _ => &[],
        }
    }

    /// The skipped lines `at` is in, if any.
    pub fn skipped_at(&self, at: usize) -> Option<&Range<usize>> {
        let i = self.skips.partition_point(|r| r.end <= at);
        self.skips.get(i).filter(|r| r.start <= at)
    }

    /// Whether `at` is in a `[!secret]` body this look hides (MD11).
    pub fn covers(&self, at: usize) -> bool {
        within(&self.bodies, at)
    }

    /// The link drawn at `at`, if any.
    pub fn link(&self, at: usize) -> Option<&Link> {
        let i = self.links.partition_point(|link| link.range.end <= at);
        self.links.get(i).filter(|link| link.range.start <= at)
    }

    /// The end of the folded section starting at `at`, if one does.
    fn skip(&self, at: usize) -> Option<usize> {
        let i = self.fold_starts.partition_point(|&(start, _)| start < at);
        self.fold_starts
            .get(i)
            .filter(|&&(start, _)| start == at)
            .map(|&(_, end)| end)
    }

    /// The heading line of the folded section `at` is in, if any.
    pub fn folded_heading(&self, at: usize) -> Option<usize> {
        // Most rows are in no fold: one search answers (MD22).
        if !within(&self.folded, at) {
            return None;
        }
        self.folds
            .iter()
            .find(|fold| fold.hidden.contains(&at))
            .map(|fold| fold.heading)
    }

    /// Whether a folded heading's line ends at `end`.
    pub fn folded_end(&self, end: usize) -> bool {
        self.heading_ends.binary_search(&end).is_ok()
    }

    /// The prefix of the row starting at `start`: a line's first row gets
    /// its first prefix, or only its section's indent while its markup is
    /// drawn as written; a wrapped row its rest prefix.
    pub fn prefix(&self, start: usize) -> Prefix<'_> {
        let lines = &self.layout.lines;
        let i = lines.partition_point(|line| line.markup.start <= start);
        let Some(line) = i.checked_sub(1).and_then(|i| lines.get(i)) else {
            return Prefix::NONE;
        };
        // A hidden secret's line: its title line's prefix, its bars.
        let i = self.secrets.partition_point(|s| s.cover.start < start);
        if let Some(secret) = self.secrets.get(i).filter(|s| s.cover.start == start)
            && let Some(title) = lines.get(secret.title)
        {
            return Prefix {
                spaces: 0,
                pieces: self.layout.prefix(&title.first),
                code: None,
                fill: title.fill,
            };
        }
        if start != line.markup.start {
            return Prefix {
                spaces: 0,
                pieces: self.layout.prefix(&line.rest),
                code: line.code,
                fill: line.fill,
            };
        }
        if !line.markup.is_empty() && !overlaps(&self.hidden, &line.markup) {
            // Still on its callout's tint, as Obsidian keeps the box
            // around the line being edited.
            return Prefix {
                spaces: line.section,
                pieces: &[],
                code: None,
                fill: line.fill,
            };
        }
        Prefix {
            spaces: 0,
            pieces: self.layout.prefix(&line.first),
            code: line.code,
            fill: line.fill,
        }
    }

    /// The tint of the viewer's blank row before the line starting at
    /// `start` (`Drawn::Gap`): the callouts' around it before its block
    /// opened, so a callout the line opens starts below it (CB13).
    pub fn gap_fill(&self, start: usize) -> Option<Color> {
        let lines = &self.layout.lines;
        let i = lines.partition_point(|line| line.markup.start <= start);
        i.checked_sub(1)
            .and_then(|i| lines.get(i))
            .filter(|line| line.markup.start == start)
            .and_then(|line| line.gap_fill)
    }

    /// How the grapheme starting at `at` is drawn, and its style. A fixed
    /// string is drawn once, at its run's start; the rest of the run is
    /// hidden.
    pub fn at(&self, at: usize) -> (Show, Style) {
        if overlaps(&self.raw, &(at..at + 1)) {
            // Code drawn as written keeps the code style (a fence, inline
            // code being edited).
            let code = overlaps(&self.code, &(at..at + 1));
            return (Show::Text, if code { CODE } else { Style::PLAIN });
        }
        if overlaps(&self.hidden, &(at..at + 1)) {
            return (Show::Hidden, Style::PLAIN);
        }
        run_at(&self.runs, at).unwrap_or((Show::Text, Style::PLAIN))
    }

    /// The boxed table line starting at `start`, if one does (step LW2).
    pub fn boxed_at(&self, start: usize) -> Option<&Boxed> {
        let i = self.boxed.binary_search_by_key(&start, |b| b.start).ok()?;
        self.boxed.get(i)
    }

    /// The columns the grapheme at `at` takes when it starts at `column`.
    pub fn width(&self, at: usize, grapheme: &str, column: usize) -> usize {
        match self.at(at).0 {
            Show::Text => width_at(grapheme, column),
            Show::Hidden => 0,
            show => show.columns().unwrap_or(0),
        }
    }
}
