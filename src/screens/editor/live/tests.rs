//! Tests of `editor::live` (`super`), in a file of their own so
//! the code file stays short (step AR10).

use proptest::prelude::*;

use super::*;
use crate::md::render::DASHES;
use crate::ui::grid::Color;

fn runs(text: &str) -> Vec<Run> {
    parse(text, true).runs
}

/// The text as live mode shows it: hidden bytes left out, fixed
/// strings in place.
fn shown(text: &str) -> String {
    runs(text)
        .iter()
        .map(|run| match run.show {
            Show::Text => text[run.range.clone()].to_owned(),
            Show::Hidden => String::new(),
            Show::Rule => DASHES.to_owned(),
            Show::Pad(n) => " ".repeat(usize::from(n)),
            Show::Sup(n) => crate::md::footnotes::superscript(n as usize),
            Show::Fixed(s) => s.to_owned(),
        })
        .collect()
}

/// Highlights (MD14): the marks hidden, the pair an element, the
/// text between on the viewer's background; as written in code.
#[test]
fn highlights_hide_their_marks() {
    let text = "a ==b *c*== d `==e==` ==f ==g==^[n]";
    assert_eq!(shown(text), "a b c d ==e== ==f g¹(n)");
    assert_eq!(style_of(text, "b").bg, HIGHLIGHT_BG);
    let c = style_of(text, "c");
    assert!(c.bg == HIGHLIGHT_BG && c.mods.contains(Mods::ITALIC));
    assert_eq!(style_of(text, " d").bg, crate::ui::grid::Color::Default);
    let parsed = parse(text, true);
    assert!(parsed.elements.contains(&(2..11)));
    assert!(parsed.elements.contains(&(26..31)));
}

/// Math (MD19): its `$` and `$$` hidden, its TeX code, each an
/// element; a `$$` alone on its line a fence.
#[test]
fn math_hides_its_marks() {
    let text = "a $x_1$ $$y$$\n\n$$\nz\n$$";
    assert_eq!(shown(text), "a x₁ y\n\n\nz\n");
    assert_eq!(style_of(text, "x"), CODE);
    let parsed = parse(text, true);
    assert!(parsed.elements.contains(&(2..7)) && parsed.code.contains(&(15..22)));
    assert_eq!(parsed.fenced, [(15..22, vec![15..17, 20..22])]);
    assert!(parsed.layout.lines[2].skip && !parsed.layout.lines[3].skip);
}

/// The style of the first shown run holding `part`.
fn style_of(text: &str, part: &str) -> Style {
    let at = text.find(part).unwrap();
    runs(text)
        .into_iter()
        .find(|run| run.show == Show::Text && run.range.contains(&at))
        .unwrap()
        .style
}

#[test]
fn inline_markup_is_hidden_and_styled() {
    let text = "a **bold** *it* ~~gone~~ `code` b";
    assert_eq!(shown(text), "a bold it gone code b");
    assert!(style_of(text, "bold").mods.contains(Mods::BOLD));
    assert!(style_of(text, "it").mods.contains(Mods::ITALIC));
    assert!(style_of(text, "gone").mods.contains(Mods::CROSSED_OUT));
    assert_eq!(style_of(text, "code"), CODE);
    assert_eq!(style_of(text, "a "), Style::PLAIN);
    // Nested: bold and italic both.
    let text = "***both***";
    assert_eq!(shown(text), "both");
    let mods = style_of(text, "both").mods;
    assert!(mods.contains(Mods::BOLD) && mods.contains(Mods::ITALIC));
    // Double backticks, and a backtick inside.
    assert_eq!(shown("``a`b``"), "a`b");
}

#[test]
fn links_show_their_words() {
    let text = "see [the site](https://example.org) and [[Note|alias]] or [[Plain]]";
    assert_eq!(shown(text), "see the site and alias or Plain");
    assert_eq!(style_of(text, "the site"), LINK);
    assert_eq!(style_of(text, "alias"), LINK);
    assert_eq!(style_of(text, "Plain"), LINK);
    assert_eq!(shown("![alt](x.png)"), "alt");
}

#[test]
fn headings_get_the_viewers_style() {
    // The leading `#`s are the line's markup, the icon the layout's
    // (step LI2): the runs show them.
    let text = "## Title\nbody";
    let style = heading_mark(pulldown_cmark::HeadingLevel::H2).1;
    assert_eq!(shown(text), "## Title\nbody");
    assert_eq!(style_of(text, "Title"), style);
    assert_eq!(style.fg, Color::Green);
    assert_eq!(style_of(text, "body"), Style::PLAIN);
    // Closing `#`s hidden; a Setext heading keeps its line break and
    // hides its underline.
    assert_eq!(shown("# A ##"), "# A");
    assert_eq!(shown("Title\n==="), "Title\n");
}

#[test]
fn line_breaks_and_other_markup_stay() {
    // A strong span over two lines keeps its line break.
    assert_eq!(shown("**a\nb**"), "a\nb");
    assert_eq!(shown("**a\r\nb**"), "a\r\nb");
    // Numbers and blank lines are shown as written; a table's pipes
    // too, its cells styled (step LT1).
    let table = "| a | **b** |\n|---|---|\n| 1 | 2 |";
    assert_eq!(shown(table), "| a | b |\n|---|---|\n| 1 | 2 |");
    assert!(style_of(table, "b").mods.contains(Mods::BOLD));
    assert!(style_of(table, "a").mods.contains(Mods::BOLD));
    assert_eq!(style_of(table, "1"), Style::PLAIN);
    for text in ["1. one\n2. two", "plain\n\n\nblank lines"] {
        assert_eq!(shown(text), text);
    }
}

/// Blocks look as in the viewer (step LE4).
#[test]
fn blocks_look_as_in_the_viewer() {
    // A task box dimmed. List markers and quotes' `>`s are leading
    // markup: the layout's (steps LI1, LI2).
    let text = "- item\n+ [ ] task";
    assert_eq!(style_of(text, "[ ]"), TASK);
    // A list's number, dimmed as in the viewer.
    assert_eq!(style_of("12) twelve", "12)"), TASK);
    assert_eq!(style_of("12) twelve", "twelve"), Style::PLAIN);
    assert_eq!(style_of(text, "item"), Style::PLAIN);
    assert_eq!(shown("> a > b"), "> a > b");
    // A fenced code block: fences hidden, rows kept, text gray.
    let text = "```rust\nlet x;\n```\nafter";
    assert_eq!(shown(text), "\nlet x;\n\nafter");
    assert_eq!(style_of(text, "let x;"), CODE);
    assert_eq!(style_of(text, "after"), Style::PLAIN);
    // An indented one stays, gray.
    let text = "    code\n";
    assert_eq!(shown(text), text);
    assert_eq!(style_of(text, "code"), CODE);
    // Rules, after a blank line (else `---` makes a heading).
    assert_eq!(shown("a\n\n---\nb"), format!("a\n\n{DASHES}\nb"));
    assert_eq!(shown("***"), DASHES);
    let rule = runs("***").into_iter().next().unwrap();
    assert_eq!(rule.style, QUOTE_BAR);
}

/// Links a click follows (step LF3): a `[[link]]` and a web address
/// the viewer makes clickable, their targets where written; another
/// address is not one.
#[test]
fn links_record_their_targets() {
    let text = "see [[Note#Head|alias]], [site](https://example.org) and [rel](notes.md)";
    let links = parse(text, true).links;
    let targets: Vec<(&str, bool, bool)> = links
        .iter()
        .map(|link| (&text[link.target.clone()], link.web, link.markdown))
        .collect();
    // A Markdown link to a note is one too (LK4).
    assert_eq!(
        targets,
        [
            ("Note#Head", false, false),
            ("https://example.org", true, false),
            ("notes.md", false, true)
        ]
    );
    assert_eq!(&text[links[0].range.clone()], "[[Note#Head|alias]]");
    // An embed is a note link too (decision 0080); an image is none.
    let text = "![[Note]] ![x](y.png)";
    let links = parse(text, true).links;
    assert_eq!(links.len(), 1);
    assert_eq!(&text[links[0].target.clone()], "Note");
}

/// Where a link's fragment leads (step LF3): a heading's text, matched
/// ignoring case; a block's start; nothing for a missing one.
/// Frontmatter as the viewer's properties (MD4): keys dimmed and
/// padded, `: `, quotes and brackets hidden, a `[[link]]` value a link
/// to follow; its fences skipped, shown with the cursor in it, each
/// line an element.
#[test]
fn frontmatter_is_drawn_as_properties() {
    let text =
        "---\ntitle: \"A\"\ntags: [x, 'y']\nup: \"[[plan#G|P]]\"\nal:\n  - one\n# c\n---\nbody";
    assert_eq!(
        shown(text),
        "\ntitle  A\ntags   x, y\nup     P\nal\none\n# c\n\nbody"
    );
    assert_eq!(style_of(text, "title"), TASK);
    assert_eq!(style_of(text, "# c"), TASK);
    assert_eq!(style_of(text, "P]"), LINK);
    let parsed = parse(text, true);
    let targets: Vec<&str> = parsed
        .links
        .iter()
        .map(|l| &text[l.target.clone()])
        .collect();
    assert_eq!(targets, ["plan#G"]);
    // The fences and the item's `  - ` have no row or are the
    // layout's; every line is an element.
    let lines = &parsed.layout.lines;
    let skipped: Vec<bool> = lines.iter().map(|l| l.skip).collect();
    assert_eq!(
        skipped,
        [true, false, false, false, false, false, false, true, false]
    );
    assert_eq!(&text[lines[5].markup.clone()], "  - ");
    assert_eq!(
        parsed.layout.prefix(&lines[5].first),
        [("       ", Style::PLAIN)]
    );
    let at = |line: &str| text.find(line).map(|i| i..i + line.len());
    for line in ["---", "title: \"A\"", "  - one", "# c"] {
        assert!(parsed.elements.contains(&at(line).unwrap()), "{line}");
    }
    assert_eq!(
        parsed.fenced,
        [(
            0..text.len() - 5,
            vec![0..3, text.len() - 8..text.len() - 5]
        )]
    );
}

/// Footnotes as the viewer draws them (MD7): a reference and a
/// definition's `[^1]:` its number, a link with a jump to the other;
/// an inline footnote `¹(text)`, its text dimmed; an unused
/// definition's number dimmed, no link. Each is an element.
#[test]
fn footnotes_are_drawn_as_numbers() {
    let text = "a[^n] b^[c *d*] e[^x]\n\n[^n]:  N\n[^z]: Z";
    assert_eq!(shown(text), "a¹ b²(c d) e[^x]\n\n¹ N\n³ Z");
    let reference = runs(text).into_iter().find(|r| r.range == (1..5)).unwrap();
    assert_eq!((reference.show, reference.style), (Show::Sup(1), LINK));
    assert_eq!(style_of(text, "c *"), TASK);
    assert_eq!(style_of(text, "d*"), add(TASK, Mods::ITALIC));
    assert_eq!(style_of(text, "N"), Style::PLAIN);
    let parsed = parse(text, true);
    let jumps: Vec<(Range<usize>, Option<usize>)> = parsed
        .links
        .iter()
        .map(|l| (l.range.clone(), l.jump))
        .collect();
    let def = text.find("[^n]:").unwrap();
    assert_eq!(
        jumps,
        [
            (1..5, Some(text.find('N').unwrap())),
            (def..def + 5, Some(1))
        ]
    );
    for element in [1..5, 7..15, def..def + 5] {
        assert!(parsed.elements.contains(&element), "{element:?}");
    }
}

#[test]
fn fragments_lead_to_their_line() {
    let body = "# Intro\ntext\n## Next *Part*\nx ^abc\n";
    assert_eq!(fragment_at(body, &Fragment::Heading("next part")), Some(16));
    assert_eq!(fragment_at(body, &Fragment::Heading("Intro")), Some(2));
    assert_eq!(fragment_at(body, &Fragment::Block("abc")), Some(28));
    assert_eq!(fragment_at(body, &Fragment::Heading("none")), None);
    assert_eq!(fragment_at(body, &Fragment::Block("zzz")), None);
    // Read as the index reads it: HTML kept, a line break one space.
    let body = "a <b>\nc\n---\n";
    assert_eq!(fragment_at(body, &Fragment::Heading("a <b> c")), Some(0));
}

/// A table's cells and column widths as drawn (step LT1): hidden
/// markup takes no column; a short row has fewer cells (step TB5),
/// a real empty one (`||`) is kept.
#[test]
fn tables_record_cells_and_widths() {
    let text = "> | a  | **bold** |\n> |:-|--:|\n> | `日本` |";
    let parsed = parse(text, true);
    let [table] = parsed.layout.tables.as_slice() else {
        panic!("one table");
    };
    assert_eq!(table.lines, 0..3);
    let cells: Vec<(usize, Vec<&str>)> = table
        .rows
        .iter()
        .map(|(line, cells)| (*line, cells.iter().map(|c| &text[c.clone()]).collect()))
        .collect();
    assert_eq!(cells, [(0, vec!["a", "**bold**"]), (2, vec!["`日本`"])]);
    let short = parse("| a | b | c |\n|-|-|-|\n| x |\n||  |\n| y | |\nz", true);
    let lens: Vec<usize> = short.layout.tables[0]
        .rows
        .iter()
        .map(|(_, c)| c.len())
        .collect();
    assert_eq!(lens, [3, 1, 2, 2, 1]);
    assert_eq!(table.widths, [4, 4]);
    // In a list, after a paragraph: its own lines.
    let text = "- x\n\n  | a |\n  |---|\n  | b |\nafter";
    let table = &parse(text, true).layout.tables[0];
    assert_eq!(table.lines, 2..5);
    assert_eq!(table.widths, [1]);
}

proptest! {
    /// Any text: the runs cover it in order, each non-empty, on char
    /// boundaries; a line break is never hidden or replaced.
    #[test]
    fn runs_cover_the_text(text in "([*_`#\\[\\]()|>~!\\\\ a\n\r-]|é|日){0,80}") {
        let mut at = 0;
        for run in runs(&text) {
            prop_assert_eq!(run.range.start, at);
            prop_assert!(run.range.start < run.range.end);
            prop_assert!(text.is_char_boundary(run.range.end));
            if run.show != Show::Text {
                prop_assert!(!text[run.range.clone()].contains(['\n', '\r']));
            }
            at = run.range.end;
        }
        prop_assert_eq!(at, text.len());
    }

    /// Any text: every byte not shown as written lies in an element,
    /// so a cursor there reveals it (step LR1).
    #[test]
    fn hidden_bytes_lie_in_elements(text in "([*_`#\\[\\]()|>~!\\\\ a\n\r-]|é|日){0,80}") {
        let parsed = parse(&text, true);
        // Per byte: two elements' hidden markup can make one run. A
        // heading's `#`s are its line's markup, which the view reveals.
        for run in parsed.runs.iter().filter(|run| run.show != Show::Text) {
            for at in run.range.clone() {
                let inside = parsed.elements.iter().any(|e| e.contains(&at))
                    || parsed.layout.lines.iter().any(|l| l.markup.contains(&at));
                prop_assert!(inside, "{} outside {:?}", at, parsed.elements);
            }
        }
    }
}
