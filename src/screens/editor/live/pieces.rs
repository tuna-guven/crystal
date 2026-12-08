//! Pieces `parse` hands off: text with its bare links (MD18), comments
//! shown as written (MD16), footnotes made room for (MD7), and the
//! frontmatter's properties (MD4).

use std::ops::Range;

use super::*;
use crate::md::Frontmatter;
use crate::md::bare::Bare;
use crate::md::props::{Part, link, rows, widest};
use crate::md::render::LINK;
use crate::ui::grid::{Mods, Style, display_width};

/// `range`, written text in `style`, its bare links (MD18) drawn as the
/// viewer draws them, each an element and a link a click follows.
pub(super) fn linked_text(
    out: &mut Runs<'_>,
    range: Range<usize>,
    style: Style,
    bare: &[Bare],
    links: &mut Vec<Link>,
) {
    let mut at = range.start;
    let i = bare.partition_point(|b| b.range.end <= at);
    for b in bare[i..].iter().take_while(|b| b.range.end <= range.end) {
        if b.range.start < at {
            continue;
        }
        out.push(at..b.range.start, Show::Text, style);
        out.element(b.range.clone());
        let link = LINK.mods(style.mods | Mods::UNDERLINED);
        out.push(b.range.clone(), Show::Text, link);
        links.push(Link {
            range: b.range.clone(),
            target: b.range.clone(),
            web: true,
            markdown: false,
            www: b.www,
            jump: None,
        });
        at = b.range.end;
    }
    out.push(at..range.end, Show::Text, style);
}

/// `runs` with every byte in one of `comments` shown as written, dimmed.
pub(super) fn as_written(runs: Vec<Run>, comments: &[Range<usize>]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::with_capacity(runs.len());
    let mut push = |range: Range<usize>, show: Show, style: Style| {
        if let Some(last) = out.last_mut()
            && last.range.end == range.start
            && (last.show, last.style) == (show, style)
            && show == Show::Text
        {
            last.range.end = range.end;
        } else {
            out.push(Run { range, show, style });
        }
    };
    let mut i = 0;
    for run in runs {
        let mut at = run.range.start;
        while at < run.range.end {
            while comments.get(i).is_some_and(|c| c.end <= at) {
                i += 1;
            }
            match comments.get(i) {
                Some(c) if c.start <= at => {
                    let end = c.end.min(run.range.end);
                    push(at..end, Show::Text, TASK);
                    at = end;
                }
                c => {
                    let end = c.map_or(run.range.end, |c| c.start.min(run.range.end));
                    // Outside, a run keeps its look: a comment starts and
                    // ends in text, so only text runs are cut.
                    push(at..end, run.show, run.style);
                    at = end;
                }
            }
        }
    }
    out
}

/// The lines wholly in a comment drawn as written: no prefix for their
/// markup, no fence skipped, no gap, no code box; no fold or table
/// starts there (nor a section: `layout::Builder`). A `[!secret]` stays
/// covered.
pub(super) fn commented(
    layout: &mut layout::Layout,
    text: &str,
    inside: &dyn Fn(&Range<usize>) -> bool,
) {
    let starts: Vec<usize> = layout.lines.iter().map(|l| l.markup.start).collect();
    let mut whole = vec![false; starts.len()];
    for (i, line) in layout.lines.iter_mut().enumerate() {
        let start = starts[i];
        let end = starts.get(i + 1).copied().unwrap_or(text.len());
        if inside(&(start..end)) {
            whole[i] = true;
            line.markup = start..start;
            line.first = 0..0;
            line.rest = 0..0;
            line.skip = false;
            line.gap = false;
            line.code = None;
        }
    }
    let line_of = |at: usize| starts.partition_point(|&s| s <= at).saturating_sub(1);
    layout.callouts.retain(|&(at, _, _)| !whole[line_of(at)]);
    layout.tables.retain(|t| {
        !t.lines
            .clone()
            .any(|i| whole.get(i).copied().unwrap_or(false))
    });
}

/// The places of footnote `n`, by number, made room for.
pub(super) fn place(
    places: &mut Vec<(Option<usize>, Option<usize>)>,
    n: usize,
) -> &mut (Option<usize>, Option<usize>) {
    if places.len() <= n {
        places.resize(n + 1, (None, None));
    }
    &mut places[n]
}

/// The frontmatter's lines drawn as the viewer's properties (MD4), as
/// `props::rows` says: keys dimmed, `: ` as the padding to the values'
/// column (`Show::Pad`), a `[[link]]` value as a link, quotes, brackets
/// and an item's `- ` hidden, a line Crystal does not read dimmed as
/// written. Each line is an element: the cursor on it shows it as
/// written.
pub(super) fn properties(
    text: &str,
    f: &Frontmatter,
    out: &mut Runs<'_>,
    lines: &mut layout::Builder<'_>,
    links: &mut Vec<Link>,
) {
    let inner = &text[f.inner.clone()];
    let rows = rows(inner);
    let widest = widest(inner, &rows);
    let at = |r: &Range<usize>| f.inner.start + r.start..f.inner.start + r.end;
    let mut items = Vec::new();
    for row in &rows {
        if row.item {
            let markup_end = row.parts.first().map_or(row.line.end, |(_, r)| r.start);
            items.push((f.inner.start + row.line.start, f.inner.start + markup_end));
        }
        // After a key: its width, for the padding before its values.
        let mut key = None;
        for (part, range) in &row.parts {
            let written = at(range);
            if let Some(width) = key.take()
                && out.pos < written.start
            {
                let pad = u16::try_from(widest.saturating_sub(width) + 2).unwrap_or(u16::MAX);
                out.push(out.pos..written.start, Show::Pad(pad), Style::PLAIN);
            }
            out.hide(out.pos..written.start);
            match part {
                Part::Key => {
                    key = Some(display_width(&text[written.clone()]));
                    out.push(written, Show::Text, TASK);
                }
                Part::Sep | Part::Raw => out.push(written, Show::Text, TASK),
                Part::Value => match link(inner, range.clone()) {
                    Some(l) => {
                        let shown = at(&l.shown);
                        links.push(Link {
                            range: written.clone(),
                            target: at(&l.target),
                            web: false,
                            markdown: false,
                            www: false,
                            jump: None,
                        });
                        out.hide(written.start..shown.start);
                        out.push(shown.clone(), Show::Text, LINK);
                        out.hide(shown.end..written.end);
                    }
                    None => out.push(written, Show::Text, Style::PLAIN),
                },
            }
        }
        out.element(at(&row.line));
    }
    out.hide(out.pos..f.all.end);
    lines.frontmatter(f, &items, u16::try_from(widest + 2).unwrap_or(u16::MAX));
}
