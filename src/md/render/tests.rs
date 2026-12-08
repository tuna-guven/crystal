//! Tests of `md::render` (`super`), in a file of their own so
//! the code file stays short (step AR10).

use super::*;
use crate::md::callout::SECRET_LINE;
use crate::md::link::clickable;
use crate::notes::settings::Settings;
use crate::ui::grid::{Grid, display_width, is_forbidden};
use std::time::{Duration, Instant};

/// The rendered rows as text, trailing spaces trimmed.
fn rows(source: &str, kind: Kind, width: u16) -> Vec<String> {
    page_rows(&render(source, kind, width, true), width)
}

/// Rows of `source` at 60 columns, the secrets in `shown` shown.
fn md_shown(source: &str, shown: &[usize]) -> Vec<String> {
    page_rows(&render_shown(source, Kind::Markdown, 60, true, shown), 60)
}

fn page_rows(page: &Page, width: u16) -> Vec<String> {
    let height = u16::try_from(page.line_count()).unwrap();
    let mut grid = Grid::new(width, height);
    let area = grid.area();
    page.draw(&mut grid, area, 0);
    (0..height)
        .map(|y| {
            let line: String = (0..width)
                .map(|x| grid.cell(x, y).unwrap().symbol())
                .collect();
            line.trim_end().to_owned()
        })
        .collect()
}

fn md(source: &str, width: u16) -> Vec<String> {
    rows(source, Kind::Markdown, width)
}

#[test]
fn kinds() {
    assert_eq!(kind_of("todo.txt"), Kind::Plain);
    assert_eq!(kind_of("Notes.TXT"), Kind::Plain);
    assert_eq!(kind_of(".txt"), Kind::Markdown);
    assert_eq!(kind_of("v1.2 plan"), Kind::Markdown);
    assert_eq!(kind_of("roadmap"), Kind::Markdown);
    assert_eq!(kind_of("日本.txt"), Kind::Plain);
}

/// The shown name drops only the title's `.txt`.
#[test]
fn shown_names() {
    assert_eq!(shown("todo.txt"), ("todo", Kind::Plain));
    assert_eq!(shown("work/Notes.TXT"), ("work/Notes", Kind::Plain));
    assert_eq!(shown("work/日本.txt"), ("work/日本", Kind::Plain));
    assert_eq!(shown("work/.txt"), ("work/.txt", Kind::Markdown));
    assert_eq!(shown("a.txt/plan"), ("a.txt/plan", Kind::Markdown));
    assert_eq!(shown("Linux Kernel"), ("Linux Kernel", Kind::Markdown));
    assert_eq!(Kind::Plain.label(), " · text");
    assert_eq!(Kind::Markdown.label(), " · markdown");
}

#[test]
fn paragraphs_wrap_with_a_blank_line_between() {
    // A line break in the note stays one.
    assert_eq!(
        md("one two three\nfour\n\nnext one", 10),
        ["one two", "three", "four", "", "next one"]
    );
}

#[test]
fn headings_and_emphasis() {
    assert_eq!(
        md("# Title\n\nSome *it* and **bold**.\n\n## Sub", 30),
        ["◉ Title", "", "  Some it and bold.", "", "  ○ Sub"]
    );
    let page = render("**b** *i* ~~s~~ `c`", Kind::Markdown, 20, true);
    let styles: Vec<Style> = page.line(0).iter().map(|r| r.style).collect();
    assert!(styles.iter().any(|s| s.mods.contains(Mods::BOLD)));
    assert!(styles.iter().any(|s| s.mods.contains(Mods::ITALIC)));
    assert!(styles.iter().any(|s| s.mods.contains(Mods::CROSSED_OUT)));
    assert!(styles.contains(&CODE));
    assert_eq!(CODE.bg, CODE_BG);
}

#[test]
fn lists_nest_and_number() {
    assert_eq!(
        md("- one\n- two\n  - deep\n- three", 20),
        ["• one", "• two", "  • deep", "• three"]
    );
    assert_eq!(md("3. c\n4. d", 20), ["3. c", "4. d"]);
    assert_eq!(
        md("- [ ] todo\n- [x] done", 20),
        ["• [ ] todo", "• [x] done"]
    );
    // A long item wraps under its own text, not under the bullet.
    assert_eq!(md("- aaa bbb ccc", 9), ["• aaa bbb", "  ccc"]);
}

#[test]
fn quotes_code_and_rules() {
    assert_eq!(md("> quoted\n> text", 20), ["│ quoted", "│ text"]);
    assert_eq!(md("> a\n>> b", 20), ["│ a", "", "│ │ b"]);
    assert_eq!(
        md("```\nfn x() {\n    y\n}\n```", 20),
        [" fn x() {", "     y", " }"]
    );
    // An empty block is one gray row.
    assert_eq!(md("```\n```", 20), [""]);
    assert_eq!(md("```\nx\n```", 3), [" x"]);
    // A line too wide wraps inside the block, which stays a gray
    // rectangle to its last column; the line keeps one number.
    let wide = "```\nab cd ef\n```";
    assert_eq!(md(wide, 7), [" ab cd", " ef"]);
    assert_eq!(numbers(wide, Kind::Markdown, 7), [1, 0]);
    let page = render(wide, Kind::Markdown, 7, true);
    let mut grid = Grid::new(7, 2);
    let area = grid.area();
    page.draw(&mut grid, area, 0);
    assert_eq!(grid.cell(6, 1).unwrap().style(), CODE);
    // In lists and quotes, after their prefix.
    assert_eq!(md("- a\n\n  ```\n  xy\n  ```", 20), ["• a", "", "   xy"]);
    assert_eq!(md("> ```\n> ab cd ef\n> ```", 9), ["│  ab cd", "│  ef"]);
    // With fewer than `MIN_CELL` columns for code: unpadded.
    assert_eq!(md("```\nab cd\n```", 4), ["ab", "cd"]);
    // A short line is gray to the block's edge: space, code, padding.
    let page = render("```\nab\nc\n```", Kind::Markdown, 20, true);
    let styles: Vec<Style> = page.line(1).iter().map(|r| r.style).collect();
    assert_eq!(styles, [CODE, CODE, CODE]);
    assert_eq!(md("a\n\n---\n\nb", 5), ["a", "", "─────", "", "b"]);
}

#[test]
fn links_images_html_tables() {
    assert_eq!(
        md("see [site](https://x.org) and <https://y.org>", 60),
        ["see site and https://y.org"]
    );
    assert_eq!(md("[[Roadmap]] and [[work/a|A]]", 40), ["Roadmap and A"]);
    assert_eq!(md("![a cat](cat.png)", 40), ["[image: a cat]"]);
    assert_eq!(md("<b>raw</b>", 40), ["<b>raw</b>"]);
    assert_eq!(
        md("| a | b |\n|---|---|\n| 1 | 2 |", 40),
        [
            "┌───┬───┐",
            "│ a │ b │",
            "├───┼───┤",
            "│ 1 │ 2 │",
            "└───┴───┘"
        ]
    );
}

/// Columns line up whatever the cells' lengths, by display width (a
/// wide character, a spelled-out escape), with the header's alignment;
/// a rule parts every two rows, and the box closes every row.
#[test]
fn tables_line_up() {
    let table = "| Name | Qty | Note |\n|:--|--:|:-:|\n| apple | 3 | ok |\n| 日本 | 120 | x |";
    assert_eq!(
        md(table, 60),
        [
            "┌───────┬─────┬──────┐",
            "│ Name  │ Qty │ Note │",
            "├───────┼─────┼──────┤",
            "│ apple │   3 │  ok  │",
            "├───────┼─────┼──────┤",
            "│ 日本  │ 120 │  x   │",
            "└───────┴─────┴──────┘"
        ]
    );
    assert_eq!(
        md("| a | b |\n|---|---|\n| x\u{1b}y | 2 |", 40),
        [
            "┌────────────┬───┐",
            "│ a          │ b │",
            "├────────────┼───┤",
            "│ x<U+001B>y │ 2 │",
            "└────────────┴───┘"
        ]
    );
    // A short row gets empty cells; the header is bold, the border
    // is not. Line 1 is the header: `│ `, then its first cell.
    let page = render("| a | b |\n|---|---|\n| 1 |", Kind::Markdown, 40, true);
    assert!(!page.line(1)[0].style.mods.contains(Mods::BOLD));
    assert!(page.line(1)[1].style.mods.contains(Mods::BOLD));
    assert_eq!(
        md("| a | b |\n|---|---|\n| 1 |", 40),
        [
            "┌───┬───┐",
            "│ a │ b │",
            "├───┼───┤",
            "│ 1 │   │",
            "└───┴───┘"
        ]
    );
}

/// A `[[link]]` in a cell is found on its row (under the top border
/// and the header's rule), and a table that cannot keep `MIN_CELL`
/// columns a cell is unboxed, its rows wrapping instead of being cut.
#[test]
fn table_links_and_wide_rows() {
    let page = render(
        "| a | b |\n|---|---|\n| [[plan]] | x |",
        Kind::Markdown,
        40,
        true,
    );
    assert_eq!(page.link_target(0), "plan");
    assert_eq!(page.link_line(0), Some(3));
    // `│ a │ b │` is 9 columns: boxed at 9, unboxed at 8.
    let table = "| a | b |\n|---|---|\n| 1 | 2 |";
    assert_eq!(md(table, 9)[0], "┌───┬───┐");
    assert_eq!(md(table, 8), ["a │ b", "────────", "1 │ 2"]);
    let rows = md("| aaaa bbbb | cccc |\n|---|---|\n| 1 | 2 |", 8);
    assert_eq!(rows, ["aaaa", "bbbb │", "cccc", "────────", "1 │ 2"]);
    // Unboxed, a cell longer than the screen pads nothing.
    let long = format!("| {} | b |\n|---|---|\n| 1 | 2 |", "x".repeat(100));
    let rows = md(&long, 8);
    assert_eq!(rows[rows.len() - 2..], ["─".repeat(8), "1 │ 2".to_owned()]);
    assert!(rows.iter().all(|r| !r.is_empty()), "{rows:?}");
    // Boxed, it wraps inside its column.
    let rows = md(&long, 40);
    assert_eq!(rows[1], format!("│ {} │ b │", "x".repeat(32)));
    assert_eq!(rows[4], format!("│ {:<32} │   │", "x".repeat(4)));
    assert_eq!(rows[6], format!("│ 1{} │ 2 │", " ".repeat(31)));
}

/// A table wider than the screen stays boxed: the narrow column keeps
/// its width, the wide one wraps at its spaces inside the box, and the
/// other cells of the row are padded down to its height. Only the
/// first row of each table row is numbered.
#[test]
fn narrow_tables_wrap_inside_the_box() {
    let table = "| Name | Note |\n|---|--:|\n| apple | red and round fruit |\n| fig | ok |";
    assert_eq!(
        md(table, 21),
        [
            "┌───────┬───────────┐",
            "│ Name  │      Note │",
            "├───────┼───────────┤",
            "│ apple │   red and │",
            "│       │     round │",
            "│       │     fruit │",
            "├───────┼───────────┤",
            "│ fig   │        ok │",
            "└───────┴───────────┘"
        ]
    );
    assert_eq!(
        numbers(table, Kind::Markdown, 21),
        [0, 1, 0, 2, 0, 0, 0, 3, 0]
    );
    // Every row fits, at every width down to the unboxed fallback.
    for width in 1..60 {
        assert_fits(&render(table, Kind::Markdown, width, true), width).unwrap();
    }
}

/// Columns that fit their share keep their width; the wider ones split
/// the rest, the widest taking the odd column; under `MIN_CELL`, none.
#[test]
fn columns_share_the_room() {
    assert_eq!(fit_columns(&[3, 4], 10), Some(vec![3, 4]));
    assert_eq!(fit_columns(&[5, 19], 14), Some(vec![5, 9]));
    assert_eq!(fit_columns(&[2, 10, 20], 13), Some(vec![2, 5, 6]));
    assert_eq!(fit_columns(&[10, 10], 7), Some(vec![3, 4]));
    assert_eq!(fit_columns(&[10, 10], 5), None);
    assert_eq!(fit_columns(&[1, 1], 1), None);
}

/// Each level has its icon and color; a heading is indented two
/// columns per level below the first, what follows it two more, and a
/// wrapped heading lines up under its text. Quotes and lists keep
/// their prefixes inside the section's indent; a heading inside them
/// gets its icon but moves nothing.
#[test]
fn headings_indent_their_sections() {
    let source = "intro\n\n# A\n\na\n\n## B\n\n### C\n\n#### D\n\n##### E\n\n###### F\n\nf\n\n# G\n\n> q\n\n- i\n\n> ## H\n\ng";
    assert_eq!(
        md(source, 40),
        [
            "intro",
            "",
            "◉ A",
            "",
            "  a",
            "",
            "  ○ B",
            "",
            "    ● C",
            "",
            "      ✿ D",
            "",
            "        ◆ E",
            "",
            "          ◇ F",
            "",
            "            f",
            "",
            "◉ G",
            "",
            "  │ q",
            "",
            "  • i",
            "",
            "  │ ○ H",
            "",
            "  g"
        ]
    );
    let page = render("# a\n\n## b", Kind::Markdown, 40, true);
    let colors: Vec<Color> = (0..page.line_count())
        .filter_map(|l| {
            page.line(l)
                .iter()
                .map(|r| r.style.fg)
                .find(|&c| c != Color::Default)
        })
        .collect();
    assert_eq!(colors, [Color::Yellow, Color::Green]);
    assert_eq!(
        md("## long heading text", 12),
        ["  ○ long", "    heading", "    text"]
    );
}

/// A section ends where the next heading of its level or higher
/// starts, or at the end of the page; headings in quotes open none.
#[test]
fn sections_end_at_the_next_peer() {
    let page = render(
        "# A\n\n## B\n\nb\n\n### C\n\n## D\n\n> # Q\n\n# E\n\ne",
        Kind::Markdown,
        40,
        true,
    );
    let got: Vec<(usize, u8, usize)> = page
        .sections()
        .iter()
        .map(|s| (s.line, s.level, s.end))
        .collect();
    // Lines: A 0, B 2, b 4, C 6, D 8, Q 10, E 12, e 14.
    assert_eq!(
        got,
        [(0, 1, 12), (2, 2, 8), (6, 3, 8), (8, 2, 12), (12, 1, 15)]
    );
}

/// An embed is drawn and followed as the note link the index counts
/// (decision 0080); an image stays `[image: alt]`. A heading's text is
/// read as the index reads it: no link address, HTML kept, a line
/// break one space.
#[test]
fn embeds_are_links_and_headings_read_as_indexed() {
    let page = render("see ![[e#H]] and ![x](y.png)", Kind::Markdown, 40, true);
    assert_eq!(page.link_count(), 1);
    assert_eq!(page.link_target(0), "e#H");
    assert_eq!(
        md("see ![[e#H]] and ![x](y.png)", 40),
        ["see e#H and [image: x]"]
    );
    let page = render(
        "# [x](rel) <b>y</b>

a
b
---",
        Kind::Markdown,
        40,
        true,
    );
    assert_eq!(page.heading_line("x <b>y</b>"), Some(0));
    assert!(page.heading_line("a b").is_some());
}

/// Frontmatter as properties (decision 0080): keys dimmed and padded,
/// list values comma-separated, an unread line as written; nothing
/// like it further down, where `---` stays a rule.
/// Inline footnotes (MD6): `^[text]` as `¹(text)`, the text dimmed
/// in place, numbered with the references; not in code, not escaped,
/// not unclosed.
#[test]
fn inline_footnotes_are_dimmed_in_place() {
    let source = "A^[one **b**] B[^r] C^[two]. `^[c]` \\^[e] ^[open\n\n[^r]: R\n";
    assert_eq!(
        md(source, 60),
        ["A¹(one b) B² C³(two). ^[c] ^[e] ^[open", "", "² R"]
    );
    let page = render(source, Kind::Markdown, 60, true);
    let mut grid = Grid::new(60, 3);
    let area = grid.area();
    page.draw(&mut grid, area, 0);
    assert_eq!(grid.cell(1, 0).unwrap().style(), PLAIN, "the number");
    assert_eq!(grid.cell(2, 0).unwrap().style(), DIM, "(");
    assert_eq!(grid.cell(3, 0).unwrap().style(), DIM, "one");
    assert!(
        grid.cell(7, 0)
            .unwrap()
            .style()
            .mods
            .contains(Mods::DIM | Mods::BOLD)
    );
    // Only the reference is a link.
    assert_eq!(page.link_count(), 2);
}

/// Highlights (MD13): the marks left out, the text between on the
/// highlight background, emphasis inside kept; an unmatched `==` and
/// one in code as written.
#[test]
fn highlights_drop_their_marks() {
    let source = "a ==b *c*== d `==e==` ==f\n\n> [!tip] ==T==\n";
    assert_eq!(md(source, 60), ["a b c d ==e== ==f", "", "  ✦ T"]);
    let page = render(source, Kind::Markdown, 60, true);
    let mut grid = Grid::new(60, 3);
    let area = grid.area();
    page.draw(&mut grid, area, 0);
    let bg = |x, y| grid.cell(x, y).unwrap().style().bg;
    assert_eq!(
        (bg(1, 0), bg(2, 0), bg(4, 0)),
        (Color::Default, HIGHLIGHT_BG, HIGHLIGHT_BG)
    );
    assert!(grid.cell(4, 0).unwrap().style().mods.contains(Mods::ITALIC));
    assert_eq!((bg(5, 0), bg(8, 0)), (Color::Default, CODE_BG));
    assert_eq!(bg(4, 2), HIGHLIGHT_BG, "in a callout's title");
}

/// Comments (MD15): hidden inline and across lines and blocks, a
/// heading or table cell in one too; one left open hides the rest;
/// code keeps its `%%`; a highlight or inline footnote cut by one
/// still ends.
#[test]
fn comments_are_hidden() {
    let source = "a %%b%% c `%%d%%`\n\n%%\n# Gone\n\n- [[gone]]\n%%\n\n\
                      | x | %%y%% |\n|---|---|\n\n==h %%i== j%% k ^[l %%m] n%% o\n\n\
                      ## Kept %%p%%\n\nq %%r\n\nnever";
    assert_eq!(
        md(source, 60),
        [
            "a  c %%d%%",
            "",
            "┌───┬──┐",
            "│ x │  │",
            "└───┴──┘",
            "",
            "h  k ¹(l  o",
            "",
            "  ○ Kept",
            "",
            "    q",
        ]
    );
    let page = render(source, Kind::Markdown, 60, true);
    assert_eq!(page.link_count(), 0);
    assert!(page.heading_line("Gone").is_none());
    assert!(page.heading_line("Kept %%p%%").is_some());
    let mut grid = Grid::new(60, 11);
    let area = grid.area();
    page.draw(&mut grid, area, 0);
    let style = |x| grid.cell(x, 6).unwrap().style();
    assert_eq!(style(0).bg, HIGHLIGHT_BG);
    assert_eq!(style(3), PLAIN, "the highlight ended");
    assert_eq!(style(10), PLAIN, "the footnote's dim ended");
    // An inline footnote from a secret's title into its body: none,
    // the title as if the body held no `]`, the text after it plain.
    let crossing = md("> [!secret] t ^[a\n> b] c\n\nafter", 60);
    assert_eq!(crossing, md("> [!secret] t ^[a\n> b c\n\nafter", 60));
    let page = render(
        "> [!secret] t ^[a\n> b] c\n\nafter",
        Kind::Markdown,
        60,
        true,
    );
    let mut grid = Grid::new(60, 4);
    let area = grid.area();
    page.draw(&mut grid, area, 0);
    assert_eq!(grid.cell(0, 3).unwrap().style(), PLAIN, "after");
    // A `%%` in a secret's body changes nothing shown.
    let with = md("> [!secret] t %%\n> a %% b\n\nafter %%\n\nend", 60);
    assert_eq!(with, md("> [!secret] t %%\n> a b\n\nafter %%\n\nend", 60));
    assert_eq!(with[1..], ["  •••••••• (click to show)", "", "end"]);
}

/// Math (MD19): TeX as written in the code style, its `_` and `*` no
/// emphasis; a `$$` alone on its line adds no row; a lone `$` text.
#[test]
fn math_is_tex_in_the_code_style() {
    let source = "a $x_1 + *b*$ c $ d\n\n$$\n\\sum_i x_i\n$$\n\nend $$y$$ *e*";
    assert_eq!(
        md(source, 60),
        ["a x₁ + *b* c $ d", "", "∑ᵢ xᵢ", "", "end y e"]
    );
    let page = render(source, Kind::Markdown, 60, true);
    let mut grid = Grid::new(60, 5);
    let area = grid.area();
    page.draw(&mut grid, area, 0);
    assert_eq!(grid.cell(2, 0).unwrap().style(), CODE);
    assert_eq!(grid.cell(0, 2).unwrap().style(), CODE);
    assert_eq!(grid.cell(1, 0).unwrap().style(), PLAIN);
    assert!(grid.cell(6, 4).unwrap().style().mods.contains(Mods::ITALIC));
}

/// Bare links (MD17): drawn and clickable as links, a `www.` one
/// opening as `https://`; trailing punctuation left out; none in code
/// or another link, nor one `clickable` refuses.
#[test]
fn bare_links_are_links() {
    let source =
        "See www.a.org/x, https://b.org. `https://c.org` [d](https://e.org) https://f.org/ä";
    assert_eq!(
        md(source, 80),
        ["See www.a.org/x, https://b.org. https://c.org d https://f.org/ä"]
    );
    let page = render(source, Kind::Markdown, 80, true);
    let mut grid = Grid::new(80, 1);
    let area = grid.area();
    page.draw(&mut grid, area, 0);
    let target = |x| grid.link_target(grid.cell(x, 0).unwrap().link());
    assert_eq!(target(4), Some("https://www.a.org/x"));
    assert_eq!(target(17), Some("https://b.org"));
    assert_eq!(target(30), None, "the period");
    assert_eq!(target(33), None, "code");
    assert_eq!(target(46), Some("https://e.org"));
    assert_eq!(target(48), None, "ä");
    assert_eq!(grid.cell(4, 0).unwrap().style(), LINK);
}

/// Callouts (MD8, CB3): no bar, the type's icon and the title bold
/// in its color, or its label; every row of the callout on its tint
/// to the right edge, blank rows too, code keeping its own gray; a
/// quote in a callout keeps its bar on the tint, a plain quote its
/// bar alone.
#[test]
fn callouts_are_tinted_boxes_with_an_icon() {
    use crate::md::callout;
    let source = "> [!tip] Use *this*\n> body\n\n> [!WARNING]-\n> careful\n\n\
                      > [!my_type] \n\n> > [!quote] inner\n> > said\n\n> plain [!note]\n\n\
                      > [!info] a\n>\n> `c`\n> > q\n";
    assert_eq!(
        md(source, 40),
        [
            "  ✦ Use this",
            "  body",
            "",
            "  ⚠ Warning",
            "  careful",
            "",
            "  ✎ my_type",
            "",
            "│   ❝ inner",
            "│   said",
            "",
            "│ plain [!note]",
            "",
            "  ℹ a",
            "",
            "  c",
            "",
            "  │ q",
        ]
    );
    let page = render(source, Kind::Markdown, 40, true);
    let mut grid = Grid::new(40, 18);
    let area = grid.area();
    page.draw(&mut grid, area, 0);
    let style = |x, y| grid.cell(x, y).unwrap().style();
    let tip = callout::look("tip");
    let on_tip = |s: Style| s.bg(tip.tint());
    assert_eq!(style(0, 0), on_tip(PLAIN), "no bar");
    assert_eq!(
        (style(2, 0), style(4, 0)),
        (on_tip(tip.title()), on_tip(tip.title()))
    );
    assert!(style(8, 0).mods.contains(Mods::ITALIC | Mods::BOLD), "this");
    assert_eq!(
        (style(2, 1), style(39, 1)),
        (on_tip(PLAIN), on_tip(PLAIN)),
        "to the edge"
    );
    assert_eq!(style(0, 2), PLAIN, "the blank row after it");
    assert_eq!(
        style(2, 6),
        callout::look("note")
            .title()
            .bg(callout::look("note").tint())
    );
    let quote = callout::look("quote").tint();
    assert_eq!(
        (style(0, 8), style(2, 8)),
        (QUOTE_BAR, PLAIN.bg(quote)),
        "the outer quote"
    );
    assert_eq!(style(39, 8), PLAIN.bg(quote));
    assert_eq!(
        (style(0, 11), style(39, 11)),
        (QUOTE_BAR, PLAIN),
        "no callout"
    );
    let info = callout::look("info").tint();
    assert_eq!(
        (style(0, 14), style(39, 14)),
        (PLAIN.bg(info), PLAIN.bg(info)),
        "blank"
    );
    assert_eq!(style(2, 15).bg, CODE_BG, "code keeps its gray");
    assert_eq!(style(3, 15).bg, info);
    assert_eq!(style(2, 17), QUOTE_BAR.bg(info), "a quote in it");
    // `secret` hides its body (`secrets_are_one_fixed_line_until_shown`).
    for (name, label, _) in callout::TYPES.into_iter().filter(|t| t.0 != "secret") {
        let source = format!("> [!{name}]\n> x");
        let look = callout::look(name);
        assert_eq!(
            md(&source, 40),
            [format!("  {} {label}", look.icon), "  x".into()]
        );
        let page = render(&source, Kind::Markdown, 40, true);
        let mut grid = Grid::new(40, 2);
        let area = grid.area();
        page.draw(&mut grid, area, 0);
        assert_eq!(
            grid.cell(0, 0).unwrap().style(),
            PLAIN.bg(look.tint()),
            "{name}"
        );
        assert_eq!(
            grid.cell(4, 0).unwrap().style(),
            look.title().bg(look.tint()),
            "{name}"
        );
    }
    // The columns drawn stay the text's, so a fold's ` …` follows it.
    let page = render("> [!tip]- T\n> b", Kind::Markdown, 40, true);
    let mut grid = Grid::new(40, 1);
    let used = page.draw_line(&mut grid, (0, 0), 40, 0, None, &mut Vec::new());
    assert_eq!(used, 5);
}

/// A foldable callout is a section (MD9): from its title's row to
/// its end, folded at first for `-`; it ends no heading's section.
#[test]
fn foldable_callouts_are_sections() {
    let source = "# A\n\n> [!tip]- T\n> b\n> c\n\ntext\n\n> [!note]+\n\n# B\n";
    let page = render(source, Kind::Markdown, 40, true);
    let got: Vec<_> = page
        .sections()
        .iter()
        .map(|s| (s.line, s.level, s.end, s.callout))
        .collect();
    assert_eq!(
        got,
        [
            (0, 1, 10, None),
            (2, 0, 5, Some(true)),
            (8, 0, 9, Some(false)),
            (10, 1, 11, None)
        ]
    );
}

/// A `[!secret]` callout (MD11): its title as any callout's, its body
/// one fixed line, a link that shows it; no grapheme of the body on
/// the screen, whatever it holds (links, a table, code, a nested
/// callout). Shown by number, it is drawn whole.
#[test]
fn secrets_are_one_fixed_line_until_shown() {
    let body = "> zulu [[yankee]] https://xray.example\n> | whiskey | v |\n> |---|---|\n\
                    > | 1 | 2 |\n>\n> ```\n> victor\n> ```\n> > [!tip]- uniform\n> > tango\n";
    let source = format!("before\n\n> [!secret] PIN\n{body}\nafter\n\n> [!Secret]\n> sierra");
    let rows = md(&source, 40);
    assert_eq!(
        rows,
        [
            "before",
            "",
            "  ⚿ PIN",
            &format!("  {SECRET_LINE}"),
            "",
            "after",
            "",
            "  ⚿ Secret",
            &format!("  {SECRET_LINE}"),
        ]
    );
    let page = render(&source, Kind::Markdown, 40, true);
    // Only the two lines are links; nothing of the bodies is a
    // section, a heading or a block.
    let secrets: Vec<_> = (0..page.link_count())
        .map(|i| page.link_secret(i))
        .collect();
    assert_eq!(secrets, [Some(0), Some(1)]);
    assert_eq!((page.link_line(0), page.link_line(1)), (Some(3), Some(8)));
    assert!(page.sections().is_empty());
    let mut grid = Grid::new(40, 10);
    let area = grid.area();
    page.draw(&mut grid, area, 0);
    let screen: String = (0..10)
        .flat_map(|y| (0..40).map(move |x| (x, y)))
        .map(|(x, y)| grid.cell(x, y).unwrap().symbol().to_owned())
        .collect();
    for word in [
        "zulu", "yankee", "xray", "whiskey", "victor", "uniform", "tango", "sierra",
    ] {
        assert!(!screen.contains(word), "{word}");
    }
    let tint = crate::md::callout::look("secret").tint();
    assert_eq!(grid.cell(2, 3).unwrap().style(), DIM.bg(tint));
    // The first shown: drawn whole, the second still hidden.
    let rows = md_shown(&source, &[0]);
    assert!(rows.iter().any(|r| r.contains("zulu")), "{rows:?}");
    assert_eq!(rows.last().unwrap(), &format!("  {SECRET_LINE}"));
    // Whatever the parser makes of the first line, nothing past it is
    // drawn: a Setext underline making it a heading, inline code or a
    // link running on into the body.
    for source in [
        "> [!secret] t\n> -\n> https://zulu.example x",
        "> [!secret] `a\n> zulu`\n> b",
        "> [!secret] [a\n> zulu](https://zulu.example)\n> b",
    ] {
        let rows = md(source, 40);
        assert!(!rows.concat().contains("zulu"), "{source:?}: {rows:?}");
        assert_eq!(
            rows.last().unwrap(),
            &format!("  {SECRET_LINE}"),
            "{source:?}"
        );
        let page = render(source, Kind::Markdown, 40, true);
        assert_eq!(page.link_count(), 1, "{source:?}: only the secret's line");
    }
    // Without a body, no line: there is nothing to hide.
    assert_eq!(md("> [!secret] only a title", 40), ["  ⚿ only a title"]);
}

/// Footnotes (MD5): a reference is its number in superscript, by
/// first reference; a definition is drawn where written, its number
/// hanging; each number is a link to the other. An undefined
/// reference stays as written; a definition no reference names has
/// a dimmed number that leads nowhere.
#[test]
fn footnotes_are_numbered_and_linked() {
    let source = "Text[^b] and[^a] again[^B] or [^x].\n\n[^a]: First\n    line.\n\n\
                      [^b]: Second.\n\n[^z]: Unused.\n";
    assert_eq!(
        md(source, 40),
        [
            "Text¹ and² again¹ or [^x].",
            "",
            "² First",
            "  line.",
            "",
            "¹ Second.",
            "",
            "³ Unused.",
        ]
    );
    let page = render(source, Kind::Markdown, 40, true);
    // The references, then the definitions' numbers; not the unused.
    let jumps: Vec<_> = (0..page.link_count())
        .map(|i| (page.link_line(i), page.footnote_jump(i)))
        .collect();
    assert_eq!(
        jumps,
        [
            (Some(0), Some(Some(5))),
            (Some(0), Some(Some(2))),
            (Some(0), Some(Some(5))),
            (Some(2), Some(Some(0))),
            (Some(5), Some(Some(0))),
        ]
    );
    let mut grid = Grid::new(40, 8);
    let area = grid.area();
    page.draw(&mut grid, area, 0);
    assert_eq!(grid.cell(4, 0).unwrap().style(), LINK);
    assert_eq!(grid.cell(0, 2).unwrap().style(), LINK);
    assert_eq!(grid.cell(0, 7).unwrap().style(), DIM);
}

#[test]
fn frontmatter_is_drawn_as_properties() {
    let source = "---\ntitle: Plan\ntags: [a, b]\nnested:\n  k: 1\n---\n# Top\n";
    assert_eq!(
        md(source, 40),
        [
            "title   Plan",
            "tags    a, b",
            "nested",
            "  k: 1",
            "",
            "◉ Top"
        ]
    );
    let page = render(source, Kind::Markdown, 40, true);
    let mut grid = Grid::new(40, 6);
    let area = grid.area();
    page.draw(&mut grid, area, 0);
    assert_eq!(grid.cell(0, 0).unwrap().style(), DIM);
    assert_eq!(grid.cell(8, 0).unwrap().style(), PLAIN);
    assert_eq!(grid.cell(2, 3).unwrap().style(), DIM);
    assert_eq!(page.number(0), Some(2));
    assert_eq!(page.number(3), Some(5));
    assert_eq!(page.heading_line("top"), Some(5));
    assert_eq!(md("---\n---\ntext", 40), ["text"]);
    // A `[[link]]` value is drawn and followed as a link.
    let source = "---\nup: \"[[plan#Goals|P]]\"\nrel: [\"[[x]]\", y]\n---\n";
    assert_eq!(md(source, 40), ["up   P", "rel  x, y"]);
    let page = render(source, Kind::Markdown, 40, true);
    assert_eq!(page.link_count(), 2);
    assert_eq!(
        (page.link_target(0), page.link_line(0)),
        ("plan#Goals", Some(0))
    );
    assert_eq!((page.link_target(1), page.link_line(1)), ("x", Some(1)));
    let rows = md("text\n\n---\ntitle: x\n---", 40);
    assert!(
        rows[2].starts_with('─') && rows[4] == "  ○ title: x",
        "{rows:?}"
    );
}

#[test]
fn links_headings_and_blocks_are_located() {
    let source =
        "# Top\n\nfirst [[a]] then\n[[b#Part|shown]]\n\n## Part\n\nA block. ^blk-1\n\n- item ^x";
    let page = render(source, Kind::Markdown, 12, true);
    assert_eq!(page.link_count(), 2);
    assert_eq!(page.link_target(0), "a");
    assert_eq!(page.link_target(1), "b#Part");
    let lines = md(source, 12);
    let line_of = |text: &str| lines.iter().position(|l| l.contains(text));
    assert!(
        lines[page.link_line(0).unwrap()].contains("first a"),
        "{lines:?}"
    );
    assert!(
        lines[page.link_line(1).unwrap()].contains("shown"),
        "{lines:?}"
    );
    assert_eq!(page.heading_line("part"), line_of("○ Part"));
    assert_eq!(page.heading_line("TOP"), Some(0));
    assert_eq!(page.heading_line("nope"), None);
    assert_eq!(page.block_line("blk-1"), line_of("A block."));
    assert_eq!(page.block_line("x"), line_of("• item"));
    assert!(
        !lines.iter().any(|l| l.contains('^')),
        "block ids are hidden: {lines:?}"
    );
    // The selected link is drawn reversed; the other is not.
    let mut grid = Grid::new(12, u16::try_from(page.line_count()).unwrap());
    let row = u16::try_from(page.link_line(1).unwrap()).unwrap();
    let mut clickable = Vec::new();
    page.draw_line(
        &mut grid,
        (0, row),
        12,
        usize::from(row),
        Some(1),
        &mut clickable,
    );
    // Both links are clickable where they are drawn.
    assert!(
        clickable
            .iter()
            .any(|c| c.target == LinkTarget::Note(1) && c.y == row)
    );
    let reversed: Vec<bool> = (0..12)
        .map(|x| {
            grid.cell(x, row)
                .unwrap()
                .style()
                .mods
                .contains(Mods::REVERSED)
        })
        .collect();
    assert!(reversed.iter().any(|&r| r), "{reversed:?}");
    let first = u16::try_from(page.link_line(0).unwrap()).unwrap();
    assert!((0..12).all(|x| {
        !grid
            .cell(x, first)
            .unwrap()
            .style()
            .mods
            .contains(Mods::REVERSED)
    }));
}

#[test]
fn block_ids() {
    assert_eq!(block_id("text ^abc"), Some((4, "abc")));
    assert_eq!(block_id("text  ^a-1  "), Some((4, "a-1")));
    assert_eq!(block_id("text^abc"), None);
    assert_eq!(block_id("text ^"), None);
    assert_eq!(block_id("text ^a b"), None);
}

#[test]
fn plain_text_is_shown_as_written() {
    assert_eq!(
        rows("# not a heading\n- not a list\n\n**x**", Kind::Plain, 40),
        ["# not a heading", "- not a list", "", "**x**"]
    );
    assert_eq!(rows("tab\there", Kind::Plain, 40), ["tab    here"]);
}

// Escape injection: ESC, CSI, OSC 52 and BiDi in every context are
// spelled out, and never reach a cell; entities that decode to a
// control character are caught too.
#[test]
fn hostile_text_is_inert_everywhere() {
    let hostile = "a\u{1b}[2J\u{9b}31m\u{1b}]52;c;aGk=\u{7}\u{202E}z";
    let sources = [
        hostile.to_owned(),
        format!("# {hostile}"),
        format!("`{hostile}`"),
        format!("```\n{hostile}\n```"),
        format!("[{hostile}](http://{hostile})"),
        format!("[[{hostile}]]"),
        format!("- {hostile}"),
        format!("> {hostile}"),
        format!("| {hostile} |\n|---|"),
        "&#27;[2J &#x9b; &#8238;".to_owned(),
    ];
    for source in &sources {
        for kind in [Kind::Markdown, Kind::Plain] {
            let shown = rows(source, kind, 30).join("\n");
            assert!(
                !shown.contains(|c| c != '\n' && is_forbidden(c)),
                "{source:?}: {shown:?}"
            );
        }
    }
    assert!(md(hostile, 80)[0].contains("<U+001B>[2J"));
    assert!(md("&#27;x", 80)[0].contains("<U+001B>x"));
}

/// A clickable link's cells, on every row it wraps to and through
/// its emphasis, carry its target and show no address; other text
/// and a refused target carry none, and the refused one keeps its
/// address.
#[test]
fn clickable_links_mark_their_cells() {
    let source = "go [to **the** site](https://e.org/x) now [f](file:///x)";
    let page = render(source, Kind::Markdown, 12, true);
    let height = u16::try_from(page.line_count()).unwrap();
    let mut grid = Grid::new(12, height);
    let area = grid.area();
    page.draw(&mut grid, area, 0);
    let shown: Vec<String> = (0..height)
        .map(|y| {
            (0..12)
                .map(|x| grid.cell(x, y).unwrap().symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect();
    assert_eq!(shown, ["go to the", "site now f", "(file:///x)"]);
    let target = |x, y| grid.link_target(grid.cell(x, y).unwrap().link());
    // "to the" on row 0 and "site" on row 1, the bold "the" too.
    for (x, y) in [(3, 0), (4, 0), (6, 0), (8, 0), (0, 1), (3, 1)] {
        assert_eq!(target(x, y), Some("https://e.org/x"), "({x}, {y})");
    }
    for (x, y) in [(0, 0), (2, 0), (5, 1), (9, 1), (0, 2)] {
        assert_eq!(target(x, y), None, "({x}, {y})");
    }
    // An entity that decodes to ESC makes the target refused.
    assert_eq!(
        md("[x](https://e.org/&#27;)", 40),
        ["x (https://e.org/<U+001B>)"]
    );
}

/// Phase 3 acceptance: every file in tests/corpus/escape renders as
/// inert text, in every context, and as its golden output.
#[test]
fn escape_corpus() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/escape");
    #[expect(
        clippy::disallowed_methods,
        reason = "test switch to rewrite golden files"
    )]
    let update = std::env::var_os("UPDATE_GOLDEN").is_some();
    let mut checked = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        if !name.ends_with(".md") || name == "README.md" {
            continue;
        }
        let source = String::from_utf8(std::fs::read(&path).unwrap()).unwrap();
        for kind in [Kind::Markdown, Kind::Plain] {
            let shown = rows(&source, kind, 60).join("\n");
            assert!(
                !shown.contains(|c| c != '\n' && is_forbidden(c)),
                "{name} {kind:?}: {shown:?}"
            );
        }
        // Every clickable link holds a target `clickable` accepts.
        let page = render(&source, Kind::Markdown, 60, true);
        let height = u16::try_from(page.line_count()).unwrap();
        let mut grid = Grid::new(60, height);
        let area = grid.area();
        page.draw(&mut grid, area, 0);
        for (x, y) in (0..height).flat_map(|y| (0..60).map(move |x| (x, y))) {
            let link = grid.cell(x, y).unwrap().link();
            if let Some(target) = grid.link_target(link) {
                assert!(clickable(target), "{name}: {target:?}");
            }
        }
        let shown = rows(&source, Kind::Markdown, 60).join("\n") + "\n";
        let golden = path.with_extension("golden");
        if update {
            std::fs::write(&golden, &shown).unwrap();
        }
        let want = std::fs::read_to_string(&golden)
            .unwrap_or_else(|_| panic!("{name}: no golden file; run with UPDATE_GOLDEN=1"));
        assert_eq!(shown, want, "{name} differs from its golden file");
        checked += 1;
    }
    assert!(checked >= 11, "only {checked} corpus files");
}

// Deep nesting neither overflows the stack nor indents without end.
#[test]
fn deep_nesting_is_bounded() {
    let started = std::time::Instant::now();
    let quotes = format!("{}deep", ">".repeat(10_000));
    let page = render(&quotes, Kind::Markdown, 40, true);
    assert!(page.line_count() >= 1);
    let lists: String = (0..2_000)
        .map(|i| format!("{}- x\n", "  ".repeat(i)))
        .collect();
    let page = render(&lists, Kind::Markdown, 40, true);
    assert!(page.line_count() >= 1);
    assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
    let shown = md(&quotes, 40);
    assert!(shown.iter().all(|l| l.chars().count() <= 40));
}

/// Hostile shapes, as (start, unit, end): the unit repeated to the size
/// wanted. Each once made a pass take time growing with the square of
/// its size. MD22: a bare link's scans, open highlight marks, comment
/// delimiters against secrets, a callout's line per nested quote, the
/// frontmatter's first line per event, many note links (LK9). Review
/// AV6: one long line (the line counter), runs of `$` (math fences);
/// brackets, emphasis and a table row in one long paragraph. A table of
/// many rows, whose every row live mode looked up by a scan of them all
/// (step PT8).
const SHAPES: &[(&str, &str, &str)] = &[
    ("", "_www.a", ""),
    ("", "(www.a.a", "ä"),
    ("www.a.org/", ")", ""),
    ("", "==a *b* ", ""),
    ("", "==a== https://a.org ", ""),
    ("", "> [!secret]\n> x\n\n%% ", ""),
    ("", "> ", "[!note] t"),
    ("---\naliases:\n", "  - a\n", "---\n"),
    ("", "[p](plan.md) [q](../a/b%20c.md#H) ", ""),
    ("", "a", ""),
    ("", "$", ""),
    ("", "[", ""),
    ("", "*a", ""),
    ("", "|a", "\n|-|\n"),
    ("x\n\n|a|b|\n|-|-|\n", "|a|b|\n", ""),
];

/// A pass over a note's whole text, by name.
type Pass = (&'static str, fn(&str));

/// The passes a note's whole text goes through: the viewer's, live
/// mode's parse, and live mode's screen drawn from it (an editor opened
/// on the text, the cursor at its start).
const PASSES: &[Pass] = &[
    ("render", |text| {
        let page = render(text, Kind::Markdown, 80, true);
        assert!(page.line_count() < usize::MAX);
    }),
    ("live", |text| {
        let _ = crate::screens::editor::live::parse(text, true);
    }),
    ("live screen", |text| {
        let mut editor = crate::screens::editor::Editor::new(text).expect("within the body limit");
        editor.set_live(true);
        let mut grid = Grid::new(80, 24);
        crate::screens::editor::view::View::live().draw(
            &mut grid,
            &mut editor,
            "n",
            Settings::default(),
        );
    }),
];

/// Linear time grows about 8 times when the input does; quadratic time
/// about 64 times.
const GROWTH_LIMIT: f64 = 16.0;

/// How many times longer `pass` takes on `shape` made 8 times as large as
/// `size` bytes, and how long the larger took. Each size the best of
/// three runs, so a busy machine counts less; the smaller counts as at
/// least 1 ms, so the jitter of a pass of microseconds cannot look like
/// growth (one that fast is measured at the larger sizes of the release
/// run instead).
fn growth(shape: (&str, &str, &str), size: usize, pass: fn(&str)) -> (f64, Duration) {
    let (start, unit, end) = shape;
    let time = |size: usize| {
        let text = format!("{start}{}{end}", unit.repeat(size / unit.len()));
        (0..3)
            .map(|_| {
                let started = Instant::now();
                pass(&text);
                started.elapsed()
            })
            .min()
            .unwrap_or_default()
    };
    let small = time(size).as_secs_f64().max(1e-3);
    let large = time(8 * size);
    (large.as_secs_f64() / small, large)
}

// Every hostile shape takes time linear in its size, in the viewer and
// live mode (decision 0080). Measured as growth from 8 to 64 KiB, not
// against a clock, so a slow or busy machine passes and quadratic code
// fails however fast it runs.
#[test]
fn hostile_shapes_take_linear_time() {
    for &shape in SHAPES {
        for &(name, pass) in PASSES {
            let (growth, took) = growth(shape, 8 << 10, pass);
            assert!(
                growth < GROWTH_LIMIT,
                "{name} of {shape:?}: 8 times the size took {growth:.1} times as long ({took:?})"
            );
        }
    }
}

// A long table drawn in live mode, from 32 to 256 KiB of rows: each of
// its lines once looked up its row by a scan of them all (step PT8), and
// 64 KiB is too small in a debug build to show it (14 times as long,
// where 256 KiB took 27 times as long). Every frame boxes the whole
// table, so that was every key.
#[test]
fn a_long_table_draws_in_linear_time() {
    let shape = ("x\n\n|a|b|\n|-|-|\n", "|a|b|\n", "");
    let screen = PASSES
        .iter()
        .find(|&&(name, _)| name == "live screen")
        .map(|&(_, pass)| pass)
        .expect("a pass of that name");
    let (growth, took) = growth(shape, 32 << 10, screen);
    assert!(
        growth < GROWTH_LIMIT,
        "8 times the rows took {growth:.1} times as long ({took:?})"
    );
}

// The same at a note's largest size (`MAX_BODY_BYTES`, 8 MiB), from 1
// MiB, in a release build: what was quadratic there took minutes to hours
// with the vault open (review AV6). Live mode only takes notes up to
// `LIVE_MAX` (1 MiB), so it is measured from 128 KiB, just under it:
// over it, the editor draws the text as written.
#[test]
#[ignore = "minutes: scripts/long-tests.sh runs it in a release build"]
fn hostile_shapes_take_linear_time_up_to_the_body_limit() {
    use crate::screens::editor::view::LIVE_MAX;
    use crate::storage::vault::codec::MAX_BODY_BYTES;
    for &shape in SHAPES {
        for &(name, pass) in PASSES {
            let largest = if name != "render" {
                LIVE_MAX - 1024
            } else {
                MAX_BODY_BYTES
            };
            let (growth, took) = growth(shape, largest / 8, pass);
            assert!(
                growth < GROWTH_LIMIT,
                "{name} of {shape:?}: 8 times the size took {growth:.1} times as long ({took:?})"
            );
        }
    }
}

// A large note renders in reasonable time and memory: one megabyte of
// short lines, as Markdown and as plain text.
#[test]
fn large_notes() {
    let big = "word ".repeat(200_000);
    let started = std::time::Instant::now();
    for kind in [Kind::Markdown, Kind::Plain] {
        let page = render(&big, kind, 80, true);
        assert!(page.line_count() > 10_000);
    }
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
}

/// Every line's width, trailing spaces left out (they hang, and the
/// grid clips them), is at most the page's.
fn assert_fits(page: &Page, width: u16) -> Result<(), String> {
    for line in 0..page.line_count() {
        // Measured as drawn: each run on its own, as `draw_selected`
        // hands it to the grid. Joining runs first would measure
        // graphemes that span two runs (`*` and U+FE0F, which the
        // parser splits) as one, which is not what is drawn.
        let runs: Vec<&str> = page
            .line(line)
            .iter()
            .filter(|r| !matches!(r.text, Text::Rule))
            .map(|r| page.text_of(&r.text))
            .collect();
        // Trailing spaces hang (the grid clips them), and may span
        // several runs: leave them all out.
        let mut runs = runs;
        while let Some(last) = runs.last_mut() {
            *last = last.trim_end_matches(' ');
            if last.is_empty() {
                runs.pop();
            } else {
                break;
            }
        }
        let shown: usize = runs.iter().map(|r| display_width(r)).sum();
        // A wide character with only one column left (a one-column
        // page, or beside an indent) gets a line of its own and the
        // grid draws a space: only that last grapheme may overflow.
        let last = runs
            .last()
            .and_then(|r| {
                unicode_segmentation::UnicodeSegmentation::graphemes(r.trim_end_matches(' '), true)
                    .next_back()
            })
            .map_or(0, display_width);
        let wide_last = last == 2 && shown - last < usize::from(width);
        if shown > usize::from(width) && !wide_last {
            return Err(format!("line {line} is {shown} wide, page {width}"));
        }
    }
    Ok(())
}

#[test]
fn no_line_is_wider_than_the_page() {
    let source = "# Heading that is long\n\n- item with words\n  1. nested numbered item\n\n> quote with a long line of text\n\n`code` and [link](http://example.org/a/long/path)\n\n> - [ ] quoted task in a list";
    for width in [1, 2, 3, 5, 13, 40] {
        for kind in [Kind::Markdown, Kind::Plain] {
            assert_fits(&render(source, kind, width, true), width).unwrap();
        }
    }
}

/// Each row's note line, `0` for none.
fn numbers(source: &str, kind: Kind, width: u16) -> Vec<u32> {
    let page = render(source, kind, width, true);
    (0..page.line_count())
        .map(|i| page.number(i).unwrap_or(0))
        .collect()
}

/// A row has the number of the note line that starts on it, counted
/// as the editor does; wrapped rows, blanks, the renderer's blank row
/// between blocks and table borders have none.
#[test]
fn rows_carry_the_note_lines_they_start() {
    let source = "# Title\n\none two three\nfour\n\n- a\n- [ ] b\n\n> q\n> r\n\n---";
    assert_eq!(
        md(source, 12),
        [
            "◉ Title",
            "",
            "  one two",
            "  three",
            "  four",
            "",
            "  • a",
            "  • [ ] b",
            "",
            "  │ q",
            "  │ r",
            "",
            "  ──────────"
        ]
    );
    assert_eq!(
        numbers(source, Kind::Markdown, 12),
        [1, 0, 2, 0, 3, 0, 4, 5, 0, 6, 7, 0, 8]
    );
    // `\r\n` is one line break, as in the editor.
    assert_eq!(numbers("a\r\nb", Kind::Markdown, 9), [1, 2]);
    // Code keeps its lines; a blank one, or one of spaces only, has
    // no number and is not counted, nor have its fences, which make
    // no row: no gap.
    let code = "a\n\n```rust\nx\n\ny\n```\n\nb";
    assert_eq!(numbers(code, Kind::Markdown, 9), [1, 0, 2, 0, 3, 0, 4]);
    assert_eq!(numbers("```\nx\n   \ny\n```", Kind::Markdown, 9), [1, 0, 2]);
    assert_eq!(numbers("> ~~~\n> x\n> ~~~", Kind::Markdown, 9), [1]);
    // A fence on a list item's line: its first code line is drawn on
    // the item's row, numbered next.
    let item = "a\n\n- ```rust\n  x\n  ```\n- b";
    assert_eq!(md(item, 20), ["a", "", "•  x", "• b"]);
    assert_eq!(numbers(item, Kind::Markdown, 20), [1, 0, 2, 3]);
    // A boxed table: rows numbered, borders not; the `|-|` line
    // under the header makes no row and is not counted: no gap.
    assert_eq!(
        numbers("| a |\n|---|\n| b |\n| c |", Kind::Markdown, 20),
        [0, 1, 0, 2, 0, 3, 0]
    );
    let unboxed = "| a | b | c |\n|-|-|-|\n| d | e | f |";
    assert_eq!(numbers(unboxed, Kind::Markdown, 8), [1, 0, 0, 2, 0]);
    // Plain text: every line its own, blanks without.
    assert_eq!(numbers("aaa bbb\n\nc", Kind::Plain, 4), [1, 0, 0, 2]);
    // Each row's line, wrapped ones included, for copying.
    let page = render("# T\n\naaa bbb\n\n| x |\n|-|", Kind::Markdown, 8, true);
    let lines: Vec<_> = (0..page.line_count()).map(|i| page.note_line(i)).collect();
    assert_eq!(
        lines,
        [Some(1), None, Some(2), Some(2), None, None, Some(3), None]
    );
    // A reference link's address is numbered by the link, not by its
    // definition further down (`ftp:` is not clickable, so its
    // address is shown).
    assert_eq!(
        numbers("[x][r] and words\n\n[r]: ftp://e.org", Kind::Markdown, 9),
        [1, 0, 0, 0]
    );
}

proptest::proptest! {
    // Numbers only go up, and never past the note's last line.
    #[test]
    fn numbers_increase_within_the_note(
        parts in proptest::collection::vec(
            proptest::sample::select(vec![
                "# ", "- ", "1. ", "> ", "```\n", "|", "|-|", "---", "\n", "\r\n", "\n\n",
                "word ", "[x][r]", "[r]: http://e.org\n", "- [ ] ", "<b>", "\t", "\u{1b}",
            ]),
            0..40,
        ),
        width in 1u16..30,
    ) {
        let source: String = parts.concat();
        let lines = u32::try_from(source.matches('\n').count()).unwrap() + 1;
        for kind in [Kind::Markdown, Kind::Plain] {
            let mut last = 0;
            for n in numbers(&source, kind, width).into_iter().filter(|&n| n > 0) {
                proptest::prop_assert!(n > last && n <= lines, "{n} after {last} of {lines}");
                last = n;
            }
        }
    }

    // Anything at all: no panic, no line wider than the page, nothing
    // forbidden on screen.
    #[test]
    fn any_text_renders_safely(source in proptest::prelude::any::<String>(), width in 1u16..40) {
        for kind in [Kind::Markdown, Kind::Plain] {
            let page = render(&source, kind, width, true);
            assert_fits(&page, width).map_err(proptest::test_runner::TestCaseError::fail)?;
            let height = u16::try_from(page.line_count().min(200)).unwrap();
            let mut grid = Grid::new(width, height);
            let area = grid.area();
            page.draw(&mut grid, area, 0);
            for y in 0..height {
                for x in 0..width {
                    let symbol = grid.cell(x, y).unwrap().symbol();
                    proptest::prop_assert!(!symbol.contains(is_forbidden));
                }
            }
        }
    }

    // Markdown-shaped text, to reach the parser's constructs.
    #[test]
    fn markdown_shapes_render_safely(
        parts in proptest::collection::vec(
            proptest::sample::select(vec![
                "# ", "## ", "- ", "1. ", "> ", "```\n", "`", "*", "**", "~~", "[", "]", "(",
                ")", "[[", "]]", "|", "---", "\n", "\n\n", "  ", "word", "日本", "&#27;",
                "<b>", "\u{1b}[2J", "\u{202E}", "\t", "- [ ] ", "![", "<https://x>",
            ]),
            0..60,
        ),
        width in 1u16..30,
    ) {
        let source: String = parts.concat();
        let page = render(&source, Kind::Markdown, width, true);
        assert_fits(&page, width).map_err(proptest::test_runner::TestCaseError::fail)?;
    }
}
