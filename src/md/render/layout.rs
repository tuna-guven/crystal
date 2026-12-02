//! Laying out lines: the prefix each line starts with (indent, list
//! marker, quote bar, callout tint), wrapping runs to the room left,
//! code blocks as gray blocks, and emitting the finished rows with their
//! note line numbers.

use super::*;
use crate::ui::grid::Color;

impl<'s> Builder<'s> {
    /// Before a new block: finish the one in progress, and leave a blank
    /// line after the previous block if it asked for one.
    pub(super) fn start_block(&mut self) {
        self.flush();
        if self.blank && !self.line_starts.is_empty() {
            self.new_row(None);
            self.blank_prefix();
        }
        self.blank = false;
    }

    /// A blank row in a callout (CB3): no bar or marker, only the tints
    /// of the callouts it is in, each from its own column, so the
    /// callout's box has no gap. Markers are left unshown.
    pub(super) fn blank_prefix(&mut self) {
        if self.prefix_width() >= self.width {
            return;
        }
        let mut tint: Option<Color> = None;
        let mut runs = Vec::new();
        let mut blank = |width: u16, tint: Option<Color>| {
            if width > 0 {
                runs.push(Run {
                    text: Text::Fixed(&SPACES[..usize::from(width)]),
                    style: on(PLAIN, tint),
                    link: None,
                    url: None,
                    at: None,
                });
            }
        };
        blank(self.section_indent, None);
        for container in self.containers.iter().take(MAX_INDENT_LEVELS) {
            match container {
                Container::Quote(_) => blank(2, tint),
                Container::Callout(t) => {
                    tint = Some(*t);
                    blank(2, tint);
                }
                Container::List(_) => {}
                Container::Item { width, .. } => blank(*width, tint),
            }
        }
        if tint.is_some() {
            self.runs.extend(runs);
            if let Some(fill) = self.fills.last_mut() {
                *fill = tint;
            }
        }
    }

    /// The prefix of the next line (quote bars, list markers or their
    /// indent), its width and the innermost callout's tint, which every
    /// part after that callout's column is on (CB3). Marks item markers
    /// as shown.
    pub(super) fn prefix(&mut self) -> (Vec<Run>, u16, Option<Color>) {
        let mut tint: Option<Color> = None;
        let mut runs = Vec::new();
        let mut width = self.section_indent;
        if width > 0 {
            runs.push(Run {
                text: Text::Fixed(&SPACES[..usize::from(width)]),
                style: PLAIN,
                link: None,
                url: None,
                at: None,
            });
        }
        for container in self.containers.iter_mut().take(MAX_INDENT_LEVELS) {
            match container {
                Container::Quote(bar) => {
                    runs.push(Run {
                        text: Text::Fixed("│ "),
                        style: on(*bar, tint),
                        link: None,
                        url: None,
                        at: None,
                    });
                    width += 2;
                }
                Container::Callout(t) => {
                    tint = Some(*t);
                    runs.push(Run {
                        text: Text::Fixed("  "),
                        style: on(PLAIN, tint),
                        link: None,
                        url: None,
                        at: None,
                    });
                    width += 2;
                }
                Container::List(_) => {}
                Container::Item {
                    marker,
                    width: w,
                    shown,
                } => {
                    if *shown {
                        runs.push(Run {
                            text: Text::Fixed(&SPACES[..usize::from(*w)]),
                            style: on(PLAIN, tint),
                            link: None,
                            url: None,
                            at: None,
                        });
                    } else {
                        let mut marker = marker.clone();
                        marker.style = on(marker.style, tint);
                        runs.push(marker);
                        *shown = true;
                    }
                    width += *w;
                }
            }
        }
        (runs, width, tint)
    }

    /// Wraps the block's content into lines.
    pub(super) fn flush(&mut self) {
        if self.content.is_empty() {
            return;
        }
        let content = std::mem::take(&mut self.content);
        // A rule is one line, whatever the width.
        let lines = if matches!(
            content.first(),
            Some(Run {
                text: Text::Rule,
                ..
            })
        ) {
            vec![content]
        } else {
            self.wrap_runs(&content, self.room())
        };
        self.emit_rows(lines);
    }

    /// The columns for text beside the prefix.
    pub(super) fn room(&self) -> u16 {
        match self.prefix_width() {
            // No room for text beside the indent: no indent.
            w if w >= self.width => self.width.max(1),
            w => self.width - w,
        }
    }

    /// Writes wrapped lines as rows, each after the prefix.
    pub(super) fn emit_rows(&mut self, lines: Vec<Vec<Run>>) {
        let indent = self.prefix_width() < self.width;
        for line in lines {
            let (prefix, _, tint) = self.prefix();
            let number = self.line_starts.len();
            for run in &line {
                if let Some(link) = run.link.and_then(|l| self.page_links.get_mut(l as usize)) {
                    link.line.get_or_insert(number);
                }
            }
            let at = line.iter().find_map(|r| r.at);
            self.new_row(at);
            if indent {
                self.runs.extend(prefix);
                // In a callout: its text on the tint, and the tint on to
                // the right edge (`Page::fills`).
                if let Some(fill) = self.fills.last_mut() {
                    *fill = tint;
                }
                self.runs.extend(line.into_iter().map(|run| Run {
                    style: on(run.style, tint),
                    ..run
                }));
            } else {
                self.runs.extend(line);
            }
        }
    }

    /// Draws the code block read so far as a gray block: each line after
    /// a gray space and padded to the widest line plus one, so the block
    /// is one gray rectangle; an empty block is one gray row. The padding
    /// is fixed text and never numbered, and there are no extra rows, so
    /// each row keeps its code line's number. A line wider than the screen
    /// wraps inside the block; only with fewer than `MIN_CELL` columns for
    /// code is the block drawn unpadded, each line wrapped.
    pub(super) fn draw_code(&mut self) {
        let content = std::mem::take(&mut self.content);
        let lines = self.split_lines(content);
        let widest = lines.iter().map(|l| self.cell_width(l)).max().unwrap_or(0);
        // A gray space before each line and after the widest.
        let inner = match usize::from(self.room()).checked_sub(2) {
            Some(most) if widest <= most => Some(widest),
            Some(most) if most >= MIN_CELL => Some(most),
            _ => None,
        };
        if let Some(inner) = inner {
            for line in lines {
                let parts = if self.cell_width(&line) <= inner {
                    vec![line]
                } else {
                    // At most the screen's width, so it fits a u16.
                    let room = u16::try_from(inner).unwrap_or(u16::MAX);
                    let mut parts = self.wrap_runs(&line, room);
                    for part in &mut parts {
                        self.trim_end(part);
                    }
                    parts
                };
                for part in parts {
                    let pad = inner.saturating_sub(self.cell_width(&part));
                    self.decorate(Text::Fixed(" "), CODE);
                    self.content.extend(part);
                    self.repeat(SPACES, pad + 1, CODE);
                    self.flush();
                }
            }
            return;
        }
        let room = self.room();
        let mut wrapped = Vec::new();
        for line in lines {
            if line.is_empty() {
                wrapped.push(line);
            } else {
                wrapped.extend(self.wrap_runs(&line, room));
            }
        }
        self.emit_rows(wrapped);
    }

    /// `content` cut at its line breaks (dropped) into lines of runs,
    /// each a range of a run's text, numbered by where it begins.
    pub(super) fn split_lines(&self, content: Vec<Run>) -> Vec<Vec<Run>> {
        let mut lines = Vec::new();
        let mut line = Vec::new();
        for run in content {
            let (Text::Source(r) | Text::Extra(_, r)) = &run.text else {
                line.push(run);
                continue;
            };
            let mut start = r.start;
            for (i, part) in self.text_of(&run.text).split('\n').enumerate() {
                if i > 0 {
                    lines.push(std::mem::take(&mut line));
                }
                if !part.is_empty() {
                    let range = start..start + part.len();
                    let text = match &run.text {
                        Text::Extra(e, _) => Text::Extra(*e, range),
                        _ => Text::Source(range),
                    };
                    // As in `wrap_runs`: note text by where this part is.
                    let at = match &run.text {
                        Text::Source(r) if run.at == Some(r.start) => Some(start),
                        _ => run.at,
                    };
                    line.push(Run {
                        text,
                        at,
                        ..run.clone()
                    });
                }
                start += part.len() + 1;
            }
        }
        lines.push(line);
        lines
    }

    /// `content` wrapped to `room` columns: lines of runs, each a piece
    /// of a run of `content` with its style, link and number.
    #[expect(
        clippy::indexing_slicing,
        reason = "wrap pieces name the spans they were made from; spans and origin have one entry per span"
    )]
    pub(super) fn wrap_runs(&self, content: &[Run], room: u16) -> Vec<Vec<Run>> {
        // Spans for wrap, each with where its text comes from.
        let mut spans: Vec<(usize, Span<'_>)> = Vec::new();
        let mut origin: Vec<&Run> = Vec::new();
        for run in content {
            let before = spans.len();
            match &run.text {
                Text::Source(r) => self.source.spans_in(r.clone(), run.style, &mut spans),
                Text::Extra(i, r) => self.extra[*i].spans_in(r.clone(), run.style, &mut spans),
                Text::Fixed(s) => spans.push((
                    0,
                    Span {
                        text: s,
                        style: run.style,
                    },
                )),
                Text::Rule => spans.push((
                    0,
                    Span {
                        text: "",
                        style: run.style,
                    },
                )),
            }
            origin.extend(std::iter::repeat_n(run, spans.len() - before));
        }
        let only: Vec<Span<'_>> = spans.iter().map(|(_, s)| *s).collect();
        let mut lines: Vec<Vec<Run>> = Vec::new();
        wrap_each(&only, room, |line| {
            let runs = line
                .iter()
                .map(|piece| {
                    let (offset, _) = spans[piece.span];
                    let run = origin[piece.span];
                    let text = match &run.text {
                        Text::Source(_) => {
                            Text::Source(offset + piece.range.start..offset + piece.range.end)
                        }
                        Text::Extra(i, _) => {
                            Text::Extra(*i, offset + piece.range.start..offset + piece.range.end)
                        }
                        Text::Fixed(s) => Text::Fixed(&s[piece.range.clone()]),
                        Text::Rule => Text::Rule,
                    };
                    // Note text numbered by where it is: by where this
                    // piece of it is. Else (a reference link's address)
                    // as the whole run.
                    let at = match &run.text {
                        Text::Source(r) if run.at == Some(r.start) => {
                            Some(offset + piece.range.start)
                        }
                        _ => run.at,
                    };
                    Run {
                        text,
                        style: only[piece.span].style,
                        link: run.link,
                        url: run.url,
                        at,
                    }
                })
                .collect();
            lines.push(runs);
        });
        lines
    }

    /// Drops the spaces at the end of `line`: wrap lets the spaces it
    /// breaks at hang past the width, which would push a cell's border.
    pub(super) fn trim_end(&self, line: &mut Vec<Run>) {
        while let Some(run) = line.last_mut() {
            let text = self.text_of(&run.text);
            let kept = text.trim_end_matches(' ').len();
            if kept == text.len() {
                return;
            }
            match &mut run.text {
                Text::Source(r) | Text::Extra(_, r) => r.end = r.start + kept,
                Text::Fixed(s) => *s = &s[..kept],
                Text::Rule => return,
            }
            if kept > 0 {
                return;
            }
            line.pop();
        }
    }

    /// Starts a row at the end of the runs. `at` is where its first note
    /// text begins: the row is numbered with that text's line if no
    /// earlier row was; a row going on with the last numbered line is
    /// marked `CONTINUES`; a row with no note text (a blank, a border),
    /// on a blank line (spaces in code), or going back to an earlier line,
    /// has none.
    pub(super) fn new_row(&mut self, at: Option<usize>) {
        let number = match at.and_then(|at| self.lines.number(self.source.as_str(), at)) {
            Some(line) if line > self.last_number => {
                self.last_number = line;
                line
            }
            Some(line) if line == self.last_number => line | CONTINUES,
            _ => 0,
        };
        self.line_starts.push(self.runs.len());
        self.numbers.push(number);
        self.fills.push(None);
    }

    /// The prefix width, without marking markers as shown.
    pub(super) fn prefix_width(&self) -> u16 {
        self.section_indent
            + self
                .containers
                .iter()
                .take(MAX_INDENT_LEVELS)
                .map(|c| match c {
                    Container::Quote(_) | Container::Callout(_) => 2,
                    Container::List(_) => 0,
                    Container::Item { width, .. } => *width,
                })
                .sum::<u16>()
    }
}
