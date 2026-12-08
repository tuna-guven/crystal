//! Tests of the note index (`super`): names, tags, links, renames, and
//! the helpers other modules' tests build notes with (`note`, `notes`,
//! `sample`).

use pulldown_cmark::{Event, LinkType, Tag};

use super::relink::link_names;
use super::scan::tags_in;
use super::*;
use crate::md::comment::{comments, hidden};
use crate::md::events;
use crate::md::notelink::note_link;
use crate::notes::model::{NoteId, NoteText, VaultId};

pub fn note(id: u8, folder: &str, title: &str, body: &str) -> Note {
    let text = |s: &str| NoteText::from_zeroizing(Zeroizing::new(s.to_owned()));
    Note {
        id: NoteId::from_bytes([id; 16]),
        folder: text(folder),
        title: text(title),
        created: 0,
        modified: 0,
        body: text(body),
    }
}

pub fn notes(list: Vec<Note>) -> Notes {
    Notes::new(VaultContents {
        vault_id: VaultId::from_bytes([1; 32]),
        generation: 1,
        notes: list,
    })
}

pub fn sample() -> Notes {
    notes(vec![
        note(
            1,
            "work/projects",
            "Roadmap",
            "Plan for #Work and #crystal.\n\nSee [[ideas]].",
        ),
        note(
            2,
            "work",
            "meeting 2026-11-07",
            "Notes about #work, #2026 is not a tag.",
        ),
        note(
            3,
            "",
            "ideas",
            "`#notatag` in code\n\n```\n#nor here\n```\n#idea/sub",
        ),
        note(4, "home", "ideas", "Other ideas, #Home."),
        note(5, "", "todo.txt", "#plain [[nolink]]"),
    ])
}

#[test]
fn names_and_lookup() {
    let n = sample();
    assert_eq!(n.name(0), "work/projects/Roadmap");
    assert_eq!(n.name(2), "ideas");
    assert_eq!(n.find("work/projects/roadmap"), Found::One(0));
    assert_eq!(n.find("Roadmap"), Found::One(0), "a unique bare title");
    assert_eq!(
        n.find("ideas"),
        Found::One(2),
        "a full name wins over titles"
    );
    assert_eq!(n.find("home/IDEAS"), Found::One(3));
    assert_eq!(n.find("nope"), Found::None);
    assert_eq!(n.find("work/nope"), Found::None);
    let more = notes(vec![note(1, "a", "x", ""), note(2, "b", "x", "")]);
    assert_eq!(more.find("x"), Found::Ambiguous(vec![0, 1]));
}

/// Nested tags (LK7): each counts for the tags above it, which take
/// the case first written; a parent's notes are its own and its
/// children's, once each; sorted part by part, a child after its
/// parent and before a sibling such as `a-x`.
#[test]
fn nested_tags_count_for_their_parents() {
    let n = notes(vec![
        note(1, "", "a", "#Proj/web/ui #proj/web"),
        note(2, "", "b", "#proj-x #PROJ/api"),
        note(3, "", "c", "---\ntags: [proj/web/ui]\n---\n"),
    ]);
    let tags: Vec<(&str, &[usize])> = n
        .tags()
        .iter()
        .map(|t| (t.shown.as_str(), t.notes.as_slice()))
        .collect();
    assert_eq!(
        tags,
        [
            ("Proj", &[0, 1, 2][..]),
            ("PROJ/api", &[1][..]),
            ("Proj/web", &[0, 2][..]),
            ("Proj/web/ui", &[0, 2][..]),
            ("proj-x", &[1][..]),
        ]
    );
    assert_eq!(n.tagged("#proj"), [0, 1, 2]);
    assert_eq!(n.tagged("proj/WEB"), [0, 2]);
    // A deep tag: eight parents and itself.
    let deep = format!("#{}", ["x"; 2000].join("/"));
    let n = notes(vec![note(1, "", "d", &deep)]);
    assert_eq!(n.tags().len(), MAX_TAG_PARENTS + 1);
}

#[test]
fn tags_from_markdown_text_only() {
    let n = sample();
    let tags: Vec<&str> = n.tags().iter().map(|t| t.shown.as_str()).collect();
    assert_eq!(tags, ["crystal", "Home", "idea", "idea/sub", "Work"]);
    assert_eq!(n.tagged("#work"), [0, 1]);
    assert_eq!(n.tagged("WORK"), [0, 1]);
    assert!(n.tagged("plain").is_empty(), "plain text has no tags");
    assert!(n.tagged("notatag").is_empty() && n.tagged("nor").is_empty());
}

#[test]
fn md_suffix_finds_the_note() {
    let n = sample();
    assert_eq!(n.find("work/projects/Roadmap.md"), Found::One(0));
    assert_eq!(n.find("roadmap.MD"), Found::One(0));
    assert_eq!(n.find("nope.md"), Found::None);
    assert_eq!(n.find(".md"), Found::None);
    let real = notes(vec![note(1, "", "x", ""), note(2, "", "x.md", "")]);
    assert_eq!(real.find("x.md"), Found::One(1), "a real title wins");
}

#[test]
fn long_headings_and_code_in_headings() {
    let long = "word ".repeat(100);
    let body = format!(
        "# {long}\n\n## Plan `#notatag` #real\n\n[[#{}]]",
        long.trim()
    );
    let n = notes(vec![note(1, "", "a", &body)]);
    assert!(n.broken_links().is_empty(), "a 500-byte heading resolves");
    assert!(n.resolve(0, "#plan #notatag #real").is_ok());
    assert!(n.tagged("notatag").is_empty(), "no tags from inline code");
    assert_eq!(n.tagged("real"), [0]);
}

#[test]
fn tag_rules() {
    let mut out = Vec::new();
    tags_in("#a b#c #d-e_f/g #12 #x1 # #é (#paren", &mut out);
    let tags: Vec<&str> = out.iter().map(|t| t.as_str()).collect();
    assert_eq!(tags, ["a", "d-e_f/g", "x1", "é"]);
}

#[test]
fn links_resolve_with_headings_and_blocks() {
    let n = notes(vec![
        note(
            1,
            "",
            "a",
            "# Intro\n\nSee [[b#Part Two]], [[b#^k3]], [[#intro]].\n\n[[nope]] [[b#Gone]] [[x]] [[b#^no]]",
        ),
        note(2, "", "b", "## Part two\n\nA paragraph. ^k3"),
        note(3, "p", "x", ""),
        note(4, "q", "x", ""),
    ]);
    assert_eq!(
        n.resolve(0, "b#Part Two"),
        Ok((1, Some(Fragment::Heading("Part Two"))))
    );
    assert_eq!(n.resolve(0, "b#^k3"), Ok((1, Some(Fragment::Block("k3")))));
    assert_eq!(
        n.resolve(0, "#intro"),
        Ok((0, Some(Fragment::Heading("intro"))))
    );
    assert_eq!(n.resolve(0, "p/x"), Ok((2, None)));
    let broken: Vec<(&str, Broken)> = n
        .broken_links()
        .into_iter()
        .map(|(_, l, b)| (l.target.as_str(), b))
        .collect();
    assert_eq!(
        broken,
        [
            ("nope", Broken::NoNote),
            ("b#Gone", Broken::NoHeading),
            ("x", Broken::Ambiguous),
            ("b#^no", Broken::NoBlock)
        ]
    );
    assert_eq!(n.backlinks(1), [0]);
    assert!(
        n.backlinks(0).is_empty(),
        "a link to itself is not a backlink"
    );
}

/// Markdown links to notes (LK2): each of Obsidian's three path forms
/// found, relative first; `.md` optional, decoded, a heading or block
/// after `#`, the same note; past the vault's top or an address,
/// nothing, and a link to another file type (even one a text note
/// is named after) no link; backlinks count them, `links` lists the
/// broken ones.
#[test]
fn markdown_links_lead_to_notes() {
    let body = "[a](plan.md) [b](../top.md) [c](sub/deep.md) [d](work/sub/deep.md) \
                [e](./plan) [f](../../x.md) [g](top) [h](../Plan%20B.md#Goals) [i](#Own) \
                [j](pic.png) [k](gone.md) ![m](plan.md) [n](https://a.org) <https://b.org> \
                [o](../top.md#Nope) [p](deep) [q](todo.txt)\n\n# Own\n";
    let n = notes(vec![
        note(1, "work", "index", body),
        note(2, "work", "plan", ""),
        note(3, "", "top", ""),
        note(4, "work/sub", "deep", ""),
        note(5, "", "Plan B", "# Goals\n"),
        note(6, "other", "plan", "[x](../work/index.md#Own) [y](/top)"),
        note(7, "", "todo.txt", ""),
    ]);
    let got: Vec<(&str, Result<usize, Broken>)> = n
        .links(0)
        .iter()
        .map(|l| (l.target.as_str(), n.resolve_link(0, l).map(|(to, _)| to)))
        .collect();
    assert_eq!(
        got,
        [
            ("plan.md", Ok(1)),
            ("../top.md", Ok(2)),
            ("sub/deep.md", Ok(3)),
            ("work/sub/deep.md", Ok(3)),
            ("./plan", Ok(1)),
            ("../../x.md", Err(Broken::NoNote)),
            ("top", Ok(2)),
            ("../Plan B.md#Goals", Ok(4)),
            ("#Own", Ok(0)),
            ("gone.md", Err(Broken::NoNote)),
            ("plan.md", Ok(1)),
            ("../top.md#Nope", Err(Broken::NoHeading)),
            ("deep", Ok(3)),
        ]
    );
    assert_eq!(n.backlinks(0), [5]);
    assert_eq!(n.backlinks(1), [0]);
    // Once each, in note order; the same note and broken links left
    // out.
    assert_eq!(n.links_from(0), [1, 2, 3, 4]);
    assert_eq!(n.links_from(5), [0, 2]);
    assert!(n.links_from(1).is_empty());
    let broken: Vec<(&str, Form)> = n
        .broken_links()
        .iter()
        .map(|(_, l, _)| (l.target.as_str(), l.form))
        .collect();
    let md = Form::Markdown;
    assert_eq!(
        broken,
        [("../../x.md", md), ("gone.md", md), ("../top.md#Nope", md)]
    );
}

#[test]
fn links_from_markdown_only() {
    let n = sample();
    let links: Vec<&str> = n.links(0).iter().map(|l| l.target.as_str()).collect();
    assert_eq!(links, ["ideas"]);
    assert!(n.links(4).is_empty());
    assert_eq!(n.links_from(0), [2]);
    assert!(n.links_from(4).is_empty(), "a text note links nowhere");
}

fn after_move(n: &Notes, moved: usize, folder: &str, title: &str) -> Vec<(usize, String)> {
    n.relinked(moved, folder, title)
        .into_iter()
        .map(|(i, text)| (i, text.as_str().to_owned()))
        .collect()
}

/// Markdown links follow a move (LK5): a bare path stays bare, a path
/// stays a vault path, a relative one relative; percent-encoded, the
/// `.md`, fragment, `<…>` form and title kept. Moving the linking note
/// rewrites its own relative links that would break.
#[test]
fn relinked_rewrites_markdown_links() {
    let body = "[a](plan.md) [b](../top.md#T) [c](work/plan.md) [d](<work/plan.md>) \
                [e](sub/deep.md) [f](#Own) [g](Top) [h](../top.md \"t\") `[x](plan.md)`\n\n# Own\n";
    let n = notes(vec![
        note(1, "work", "index", body),
        note(2, "work", "plan", ""),
        note(3, "", "top", "# T\n"),
        note(4, "work/sub", "deep", ""),
    ]);
    assert_eq!(
        after_move(&n, 1, "archive", "Old plan"),
        [(
            0,
            "[a](Old%20plan.md) [b](../top.md#T) [c](archive/Old%20plan.md) \
             [d](<archive/Old%20plan.md>) [e](sub/deep.md) [f](#Own) [g](Top) \
             [h](../top.md \"t\") `[x](plan.md)`\n\n# Own\n"
                .to_owned()
        )]
    );
    assert_eq!(
        after_move(&n, 0, "deep/x", "index"),
        [(
            0,
            "[a](plan.md) [b](../../top.md#T) [c](work/plan.md) [d](<work/plan.md>) \
             [e](work/sub/deep.md) [f](#Own) [g](Top) [h](../../top.md \"t\") \
             `[x](plan.md)`\n\n# Own\n"
                .to_owned()
        )]
    );
    // A title holding `](` and the path: only the destination moves
    // (LK9); a link inside a link's text too.
    let n = notes(vec![
        note(
            1,
            "",
            "a",
            "[t](plan.md \"x](plan.md\") [`](plan.md` ![i](plan)](plan)",
        ),
        note(2, "", "plan", ""),
    ]);
    assert_eq!(
        after_move(&n, 1, "", "goal"),
        [(
            0,
            "[t](goal.md \"x](plan.md\") [`](plan.md` ![i](goal)](goal)".to_owned()
        )]
    );
    // A name needing escapes; a link to another file type is no link.
    let n = notes(vec![
        note(1, "", "a", "[p](plan) ![i](pic.png)"),
        note(2, "", "plan", ""),
    ]);
    assert_eq!(
        after_move(&n, 1, "", "50% (draft) [v1]"),
        [(
            0,
            "[p](50%25%20%28draft%29%20%5Bv1%5D) ![i](pic.png)".to_owned()
        )]
    );
    // A `#` in the name: no link can name it, so none is written.
    assert!(after_move(&n, 1, "", "a #1").is_empty());
}

/// Links to the moved note follow it, keeping their shown text and
/// fragment; code, broken links and plain text notes are left alone.
#[test]
fn relinked_follows_the_moved_note() {
    let n = notes(vec![
        note(1, "", "plan", "Self: [[plan#Goals]]."),
        note(
            2,
            "",
            "index",
            "[[plan]], [[plan|the plan]], [[Plan#^b1]], ![[plan]], [[plan.md]]\n\n\
             `[[plan]]` [[missing]] [[#Top]]\n\n```\n[[plan]]\n```",
        ),
        note(3, "", "list.txt", "[[plan]]"),
    ]);
    assert_eq!(
        after_move(&n, 0, "work", "goals"),
        [
            (0, "Self: [[goals#Goals]].".to_owned()),
            (
                1,
                "[[goals]], [[goals|the plan]], [[goals#^b1]], ![[goals]], [[goals]]\n\n\
                 `[[plan]]` [[missing]] [[#Top]]\n\n```\n[[plan]]\n```"
                    .to_owned()
            ),
        ]
    );
    // Only the folder changes: bare-title links stay as they are.
    assert!(after_move(&n, 0, "work", "plan").is_empty());
}

/// Frontmatter (decision 0080): its `tags` property holds tags, and a
/// value that is one `[[link]]` is a link, moved with its note; a
/// `#word` elsewhere in it is no tag, and a link inside other text is
/// none.
#[test]
fn frontmatter_tags_and_links() {
    let body = "---\ntags: [work, \"#idea/sub\", 12]\n# not: #tag\nup: \"[[plan#Goals|P]]\"\nrel:\n  - \"[[plan]]\"\n  - see [[plan]]\n---\nText #body [[plan]]\n";
    let n = notes(vec![note(1, "", "a", body), note(2, "", "plan", "")]);
    let tags: Vec<&str> = n.tags().iter().map(|t| t.shown.as_str()).collect();
    assert_eq!(tags, ["body", "idea", "idea/sub", "work"]);
    let links: Vec<&str> = n.links(0).iter().map(|l| l.target.as_str()).collect();
    assert_eq!(links, ["plan#Goals", "plan", "plan"]);
    let page = crate::md::render::render(body, Kind::Markdown, 60, true);
    let drawn: Vec<&str> = (0..page.link_count())
        .map(|i| page.link_target(i))
        .collect();
    assert_eq!(drawn, links, "the viewer draws the links the index has");
    assert_eq!(n.backlinks(1), [0]);
    let moved = after_move(&n, 1, "", "goals");
    assert_eq!(
        moved,
        [(
            0,
            body.replace("[[plan#", "[[goals#")
                .replace("\"[[plan]]", "\"[[goals]]")
                .replace("#body [[plan]]", "#body [[goals]]")
        )]
    );
}

/// A new title another note has: links to the moved note get its full
/// name, and bare links to the other note get the other's full name,
/// so neither becomes ambiguous.
#[test]
fn relinked_keeps_links_unambiguous() {
    let n = notes(vec![
        note(1, "", "draft", ""),
        note(2, "home", "ideas", ""),
        note(3, "", "index", "[[draft]] [[ideas]] [[home/ideas]]"),
    ]);
    assert_eq!(
        after_move(&n, 0, "work", "Ideas"),
        [(2, "[[work/Ideas]] [[home/ideas]] [[home/ideas]]".to_owned())]
    );
}

/// Found by review: `[[plan.md]]` led to `plan` (dropping `.md`), and
/// a note renamed `plan.md` captured it, as an exact name comes first.
/// The link now gets `plan`'s full name; the same for a full name.
#[test]
fn relinked_keeps_links_a_new_name_would_capture() {
    let n = notes(vec![
        note(1, "", "plan", ""),
        note(2, "work", "plan", ""),
        note(3, "", "x", ""),
        note(4, "", "index", "[[plan.md]] [[work/plan.md]] [[x]]"),
    ]);
    assert_eq!(
        after_move(&n, 2, "", "plan.md"),
        [(3, "[[plan]] [[work/plan.md]] [[plan.md]]".to_owned())]
    );
    // `x` to `work/plan.md`: its new title captures `[[plan.md]]` and
    // its full name `[[work/plan.md]]`; both keep their notes.
    assert_eq!(
        after_move(&n, 2, "work", "plan.md"),
        [(3, "[[plan]] [[work/plan]] [[plan.md]]".to_owned())]
    );
}

proptest::proptest! {
    /// After any valid `mv`, or `new` (`create`), every link that led
    /// to one note leads to the same note, among names chosen to
    /// collide: titles that differ in case or by `.md`, the same title
    /// in several folders.
    #[test]
    fn mv_and_new_keep_every_link_leading_where_it_did(
        names in proptest::collection::vec((0..3usize, 0..5usize), 2..6),
        links in proptest::collection::vec(proptest::collection::vec(0..LINKS.len(), 0..6), 6),
        md in proptest::collection::vec(proptest::collection::vec(0..MD_LINKS.len(), 0..6), 6),
        moved in 0..6usize,
        to in (0..3usize, 0..5usize),
        create in proptest::prelude::any::<bool>(),
    ) {
        // Unique names, as the vault requires.
        let mut list: Vec<(&str, &str)> = Vec::new();
        for (f, t) in names {
            let name = (FOLDERS[f], TITLES[t]);
            let key = unique_key(name.0, name.1);
            if !list.iter().any(|(f, t)| unique_key(f, t) == key) {
                list.push(name);
            }
        }
        // `new`: the index the new note gets, which no note has.
        let moved = if create { list.len() } else { moved % list.len() };
        let (folder, title) = (FOLDERS[to.0], TITLES[to.1]);
        let new_key = unique_key(folder, title);
        let taken = list
            .iter()
            .enumerate()
            .any(|(i, (f, t))| i != moved && unique_key(f, t) == new_key);
        // `mv` and `new` refuse these; nothing to check.
        if taken || list.get(moved) == Some(&(folder, title)) {
            return Ok(());
        }
        let body = |i: usize| -> String {
            let wiki = links[i].iter().map(|&l| format!("[[{}]] ", LINKS[l]));
            let md = md[i].iter().map(|&l| format!("[m]({}) ", MD_LINKS[l]));
            wiki.chain(md).collect()
        };
        let before = notes(
            list.iter()
                .enumerate()
                .map(|(i, (f, t))| note(i as u8, f, t, &body(i)))
                .collect(),
        );
        let mut bodies: Vec<String> = (0..list.len()).map(body).collect();
        for (i, text) in before.relinked(moved, folder, title) {
            bodies[i] = text.as_str().to_owned();
        }
        let mut renamed: Vec<Note> = list
            .iter()
            .enumerate()
            .map(|(i, &(f, t))| {
                let (f, t) = if i == moved { (folder, title) } else { (f, t) };
                note(i as u8, f, t, &bodies[i])
            })
            .collect();
        if create {
            renamed.push(note(9, folder, title, ""));
        }
        let after = notes(renamed);
        for i in 0..list.len() {
            let old_body = before.note(i).body.as_str();
            let new_body = after.note(i).body.as_str();
            let old = link_names(old_body);
            let new = link_names(new_body);
            proptest::prop_assert_eq!(old.len(), new.len());
            // Markdown links (LK5): each that led to a note still does,
            // the moved note's own relative ones too.
            let markdown = |n: &Notes| -> Vec<usize> {
                (0..n.links(i).len())
                    .filter(|&k| n.links(i)[k].form == Form::Markdown)
                    .collect()
            };
            let (old_md, new_md) = (markdown(&before), markdown(&after));
            proptest::prop_assert_eq!(old_md.len(), new_md.len());
            for (&o, &k) in old_md.iter().zip(&new_md) {
                let (o, k) = (&before.links(i)[o], &after.links(i)[k]);
                if let Ok((target, _)) = before.resolve_link(i, o) {
                    let now = after.resolve_link(i, k).map(|(t, _)| t);
                    proptest::prop_assert_eq!(
                        now, Ok(target),
                        "{:?} -> {:?} in note {} of {:?}, {} {}/{}",
                        o.target.as_str(), k.target.as_str(), i, list,
                        list.get(moved).map_or("new", |_| "mv"), folder, title
                    );
                }
            }
            for (o, n) in old.into_iter().zip(new) {
                if let Found::One(target) = before.find(&old_body[o.clone()]) {
                    let now = after.find(&new_body[n.clone()]);
                    proptest::prop_assert!(
                        matches!(now, Found::One(t) if t == target),
                        "{:?} -> {:?} in {:?}, {} {}/{}",
                        &old_body[o], &new_body[n], list,
                        list.get(moved).map_or("new", |_| "mv"), folder, title
                    );
                }
            }
        }
    }
}

const FOLDERS: [&str; 3] = ["", "a", "a/b"];
const TITLES: [&str; 5] = ["plan", "Plan.md", "plan.md", "goals", "x"];
/// Markdown link destinations as written (LK5): bare, `.md`, relative,
/// up, from the vault's top, escaped, in angle brackets, past the top.
const MD_LINKS: [&str; 12] = [
    "plan.md",
    "plan",
    "./plan.md",
    "../plan.md",
    "a/plan.md",
    "b/plan",
    "../../x.md",
    "a/b/goals",
    "Plan%2Emd",
    "<a/plan.md>",
    "../a/goals.md",
    "x",
];

const LINKS: [&str; 10] = [
    "plan",
    "PLAN",
    "plan.md",
    "plan.md.md",
    "a/plan",
    "a/plan.md",
    "a/b/plan",
    "goals",
    "a/goals",
    "x|shown",
];

/// As in Obsidian, an embed is a link: it counts for backlinks, and a
/// broken one is reported.
#[test]
fn embeds_are_links() {
    let n = notes(vec![
        note(1, "", "a", "![[b]] ![[gone]]"),
        note(2, "", "b", ""),
    ]);
    assert_eq!(n.backlinks(1), [0]);
    let broken: Vec<&str> = n
        .broken_links()
        .iter()
        .map(|(_, l, _)| l.target.as_str())
        .collect();
    assert_eq!(broken, ["gone"]);
}

/// Notes built from pieces of the Markdown Crystal knows and of the
/// syntax it will learn (decision 0080), one block prefix per line.
fn markdown() -> impl proptest::strategy::Strategy<Value = String> {
    use proptest::prelude::*;
    let prefix = prop::sample::select(vec![
        "",
        "",
        "- ",
        "1. ",
        "> ",
        "> [!tip] ",
        "# ",
        "## ",
        "```",
        "    ",
        "| a | b |",
        "|---|---|",
        "---",
        "* [ ] ",
        "[^1]: ",
        "$$",
    ]);
    let piece = prop::sample::select(vec![
        "[[a]]",
        "[[b#H]]",
        "[[c|d]]",
        "![[e]]",
        "[[#H]]",
        "[t](a.md)",
        "[t](b%20c.md#H)",
        "![i](c)",
        "[w](https://x.y)",
        "[p](p.png)",
        "(",
        ")",
        "~~",
        "~",
        "`",
        "*",
        "_",
        "#t",
        "\\",
        "$",
        "|",
        "[^1]",
        "^[",
        "]",
        "==",
        "%%",
        " ",
        "x",
        "<b>",
    ]);
    prop::collection::vec((prefix, prop::collection::vec(piece, 0..8)), 0..10).prop_map(|lines| {
        lines
            .into_iter()
            .map(|(p, t)| format!("{p}{}", t.concat()))
            .collect::<Vec<_>>()
            .join("\n")
    })
}

proptest::proptest! {
    /// The index and the screen parse a note the same way (md::OPTIONS):
    /// the links the index counts are the ones the viewer draws, in
    /// order (but those in a comment, MD15), and every indexed heading
    /// is one the viewer and live mode can jump to.
    #[test]
    fn index_and_screen_agree(body in markdown()) {
        let page = crate::md::render::render(&body, Kind::Markdown, 80, true);
        let indexed = scan(&body);
        // A footnote's number is no link to a note.
        let drawn: Vec<&str> = (0..page.link_count())
            .filter(|&i| page.footnote_jump(i).is_none())
            .map(|i| page.link_target(i))
            .collect();
        // A link wholly in a comment (MD15) is indexed, not drawn:
        // the frontmatter's come first, then one per link event the
        // index counts (a `[[link]]`, or a Markdown one naming a note).
        let comments = comments(&body);
        let counted = |e: &Event<'_>| match e {
            Event::Start(
                Tag::Link { link_type: LinkType::WikiLink { .. }, .. }
                | Tag::Image { link_type: LinkType::WikiLink { .. }, .. },
            ) => true,
            Event::Start(
                Tag::Link { link_type, dest_url, .. } | Tag::Image { link_type, dest_url, .. },
            ) => {
                !matches!(link_type, LinkType::Autolink | LinkType::Email)
                    && note_link(dest_url).is_some_and(|l| !l.file)
            }
            _ => false,
        };
        let shown: Vec<bool> = events(&body)
            .filter(|(e, _)| counted(e))
            .map(|(_, r)| !hidden(&comments, &body, &r))
            .collect();
        let front = indexed.links.len() - shown.len();
        let links: Vec<&str> = indexed
            .links
            .iter()
            .enumerate()
            .filter(|&(i, _)| i < front || shown[i - front])
            .map(|(_, l)| l.target.as_str())
            .collect();
        proptest::prop_assert_eq!(links, drawn);
        for heading in &indexed.headings {
            proptest::prop_assert!(page.heading_line(heading).is_some());
            let jump = crate::screens::editor::live::fragment_at(&body, &Fragment::Heading(heading));
            proptest::prop_assert!(jump.is_some());
        }
    }
}
