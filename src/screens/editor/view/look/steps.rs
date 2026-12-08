//! The steps `Look::new` runs for one frame: which `[!secret]` bodies stay
//! covered, which runs the cursor or the selection reveals (drawn as
//! written), which lines are skipped for their prefix, and the gaps live
//! mode leaves; and the range helpers they share (sorted, merged).

use std::ops::Range;

use super::*;
use crate::md::callout::SECRET_LINE;
use crate::screens::editor::live::layout::Layout;
use crate::screens::editor::live::{Parsed, Run, Show};
use crate::ui::grid::{Mods, Style};

/// A `[!secret]` callout not being edited (MD11): its body hidden, its
/// first line drawn as one fixed line (`SECRET_LINE`) with its title
/// line's prefix, the rest folded behind it.
pub(super) struct Secret {
    /// The title line's index in `Layout::lines`.
    pub(super) title: usize,
    /// The body.
    pub(super) body: Range<usize>,
    /// The body's first line, without its line break: one fixed run.
    pub(super) cover: Range<usize>,
}

/// The `[!secret]` callouts not being edited: neither the cursor nor the
/// selection is on their lines (MD11).
pub(super) fn secrets(layout: &Layout, text: &str, editing: Editing) -> Vec<Secret> {
    let lines = &layout.lines;
    let mut out = Vec::new();
    for (start, body) in &layout.secrets {
        let last = if text[..body.end].ends_with('\n') {
            body.end - 1
        } else {
            body.end
        };
        if editing.on_lines(*start, last) {
            continue;
        }
        let title = lines.partition_point(|line| line.markup.start < *start);
        let end = text[body.start..]
            .find('\n')
            .map_or(text.len(), |i| body.start + i);
        let end = if text[..end].ends_with('\r') {
            end - 1
        } else {
            end
        };
        if title < lines.len() && body.start < end {
            out.push(Secret {
                title,
                body: body.clone(),
                cover: body.start..end,
            });
        }
    }
    out
}

/// `ranges` (sorted by start) merged where they overlap: sorted and
/// apart, so whether one holds an offset is one search (`within`).
pub(super) fn merged_ranges(ranges: impl Iterator<Item = Range<usize>>) -> Vec<Range<usize>> {
    let mut sorted: Vec<Range<usize>> = ranges.filter(|r| !r.is_empty()).collect();
    sorted.sort_by_key(|r| r.start);
    let mut out: Vec<Range<usize>> = Vec::with_capacity(sorted.len());
    for r in sorted {
        match out.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

/// Whether `at` is in one of `ranges` (`merged_ranges`).
pub(super) fn within(ranges: &[Range<usize>], at: usize) -> bool {
    let i = ranges.partition_point(|r| r.end <= at);
    ranges.get(i).is_some_and(|r| r.start <= at)
}

/// Whether `range` meets one of `ranges` (`merged_ranges`).
pub(super) fn meets(ranges: &[Range<usize>], range: &Range<usize>) -> bool {
    let i = ranges.partition_point(|r| r.end <= range.start);
    ranges.get(i).is_some_and(|r| r.start < range.end)
}

/// `runs` with each secret's first line one fixed run, dimmed. Runs and
/// covers are both in order: one pass (MD22).
pub(super) fn covered(runs: Vec<Run>, secrets: &[Secret]) -> Vec<Run> {
    if secrets.is_empty() {
        return runs;
    }
    let mut out = Vec::with_capacity(runs.len());
    let mut first = 0;
    for run in runs {
        let mut at = run.range.start;
        while secrets.get(first).is_some_and(|s| s.cover.end <= at) {
            first += 1;
        }
        let near = secrets[first.min(secrets.len())..]
            .iter()
            .take_while(|s| s.cover.start < run.range.end);
        for cover in near.map(|s| &s.cover) {
            if cover.end <= at || run.range.end <= cover.start {
                continue;
            }
            if at < cover.start {
                out.push(Run {
                    range: at..cover.start,
                    ..run.clone()
                });
            }
            if at <= cover.start {
                out.push(Run {
                    range: cover.clone(),
                    show: Show::Fixed(SECRET_LINE),
                    style: Style::PLAIN.mods(Mods::DIM),
                });
            }
            at = cover.end.max(at);
        }
        if at < run.range.end {
            out.push(Run {
                range: at..run.range.end,
                ..run
            });
        }
    }
    out
}

/// The lines live mode does not draw (step LV1), as `Look::skips` says:
/// fences and Setext underlines, the viewer giving them no row. One a
/// revealed element covers (a code block's fence while the cursor is in
/// it) is drawn. Blank lines are drawn as written (step BL1), as in
/// Obsidian's live preview: hiding them hid the lines Enter added.
pub(super) fn skipped(layout: &Layout, text: &str, raw: &[Range<usize>]) -> Vec<Range<usize>> {
    let lines = &layout.lines;
    let mut skips = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let start = line.markup.start;
        let next = lines.get(i + 1).map_or(text.len(), |l| l.markup.start);
        // Its end: its line break, the text's end for the last line.
        let end = if next > start && i + 1 < lines.len() {
            next - 1
        } else {
            next
        };
        if line.skip && next > start && !overlaps(raw, &(start..end.max(start + 1))) {
            skips.push(start..next);
        }
    }
    skips
}

/// The drawn rows grouped by the line they go before, in their order
/// (`rank`, then as found), sorted by line (step LW1).
pub(super) fn by_line(mut drawn: Vec<(usize, u8, Drawn)>) -> Vec<(usize, Vec<Drawn>)> {
    drawn.sort_by_key(|&(line, rank, _)| (line, rank));
    let mut out: Vec<(usize, Vec<Drawn>)> = Vec::new();
    for (line, _, row) in drawn {
        match out.last_mut() {
            Some((last, rows)) if *last == line => rows.push(row),
            _ => out.push((line, vec![row])),
        }
    }
    out
}

/// How the run of `runs` (sorted) holding `at` draws it, if one does: a
/// fixed string or a cell border at its start, nothing on its other
/// bytes.
pub(super) fn run_at(runs: &[Run], at: usize) -> Option<(Show, Style)> {
    let run = runs.get(runs.partition_point(|run| run.range.end <= at))?;
    (run.range.start <= at).then(|| match run.show {
        show if show.columns().is_some() && at != run.range.start => (Show::Hidden, run.style),
        show => (show, run.style),
    })
}

/// `runs` with the bytes of `raw` (sorted, merged) drawn as written
/// (step TB1): what they measure is what is drawn, so a boxed table's
/// columns, wrapping and padding count markup revealed in a cell at its
/// written width. A run split by `raw` keeps its show on its first part;
/// a fixed string's later parts are hidden, as `run_at` draws them. Runs
/// `raw` does not touch are kept as they are, so drawing (`Look::at`,
/// which checks `raw` first) is unchanged.
pub(super) fn revealed(runs: Vec<Run>, raw: &[Range<usize>]) -> Vec<Run> {
    if raw.is_empty() {
        return runs;
    }
    let mut out = Vec::with_capacity(runs.len());
    for run in runs {
        if !overlaps(raw, &run.range) {
            out.push(run);
            continue;
        }
        let mut at = run.range.start;
        while at < run.range.end {
            let i = raw.partition_point(|r| r.end <= at);
            let (inside, stop) = match raw.get(i) {
                Some(r) if r.start <= at => (true, r.end.min(run.range.end)),
                Some(r) => (false, r.start.min(run.range.end)),
                None => (false, run.range.end),
            };
            let show = match run.show {
                _ if inside => Show::Text,
                show if at == run.range.start || show == Show::Text => show,
                _ => Show::Hidden,
            };
            out.push(Run {
                range: at..stop,
                show,
                style: run.style,
            });
            at = stop;
        }
    }
    out
}

/// Whether `range` overlaps one of the sorted, disjoint `ranges`.
pub(super) fn overlaps(ranges: &[Range<usize>], range: &Range<usize>) -> bool {
    let i = ranges.partition_point(|r| r.end <= range.start);
    ranges.get(i).is_some_and(|r| r.start < range.end)
}

/// Sorts `ranges` and joins those that overlap or touch.
pub(super) fn merged(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|r| r.start);
    let mut out: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        match out.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => out.push(range),
        }
    }
    out
}

/// Step 1, what is drawn as written: the elements the cursor is in or
/// beside (both ends count, so the cursor just after `**b**` reveals it)
/// or the selection overlaps, and a line's markup when the cursor is in
/// it, the selection or a revealed element (a heading, a code block)
/// overlaps it (sorted, merged). Every other line's markup is hidden
/// behind its prefix (the second list, sorted).
pub(super) fn reveal(parsed: &Parsed, editing: Editing) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let cursor = editing.cursor;
    // The cursor or the selection in a fenced code block shows its
    // fences; its code stays styled, so it is typed in yellow on gray.
    let fences = parsed
        .fenced
        .iter()
        .filter(|(block, _)| (block.start..=block.end).contains(&cursor) || editing.selects(block))
        .flat_map(|(_, fences)| fences.iter().filter(|f| !f.is_empty()).cloned());
    // A selection keeps the styled look (step S2): all markup hidden but
    // those fences, which the press showed; hiding them as the drag
    // started moved the rows under the mouse, and the selection flickered.
    if !editing.selection.is_empty() {
        let lines = parsed.layout.lines.iter();
        let hidden = lines
            .map(|line| line.markup.clone())
            .filter(|m| !m.is_empty());
        return (merged(fences.collect()), hidden.collect());
    }
    let elements = parsed
        .elements
        .iter()
        .filter(|e| (e.start..=e.end).contains(&cursor) || editing.selects(e))
        .cloned()
        .collect();
    let elements = merged(elements);
    let mut raw = elements.clone();
    raw.extend(fences);
    let mut hidden = Vec::new();
    for line in &parsed.layout.lines {
        let markup = &line.markup;
        if markup.is_empty() {
            continue;
        }
        if markup.contains(&cursor) || editing.selects(markup) || overlaps(&elements, markup) {
            raw.push(markup.clone());
        } else {
            hidden.push(markup.clone());
        }
    }
    (merged(raw), hidden)
}

/// Step 4, the viewer's blank rows between blocks (step LV2): each drawn
/// row's line, its rank (`GAP`) and the row. A gap before a skipped line
/// (a fence) goes before the next line drawn; none inside a folded
/// section or past the text, and one per line.
pub(super) fn gaps(layout: &Layout, text: &str, hiding: &Hiding) -> Vec<(usize, u8, Drawn)> {
    let mut drawn: Vec<(usize, u8, Drawn)> = Vec::new();
    for line in layout.lines.iter().filter(|line| line.gap) {
        let at = hiding.past_skipped(line.markup.start);
        if at < text.len() && hiding.open(at) && drawn.last().is_none_or(|d| d.0 != at) {
            drawn.push((at, GAP, Drawn::Gap));
        }
    }
    drawn
}
