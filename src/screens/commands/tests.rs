//! Tests of `commands` (`super`), in a file of their own so
//! the code file stays short (step AR10).

use super::*;
use crate::notes::index::tests::{note, notes, sample};
use crate::screens::shell::Shell;
use crate::storage::vault::VaultName;
use crate::ui::grid::Grid;

/// The output of `line` as text rows (the screen is tall enough).
fn output(notes: &Notes, line: &str) -> Vec<String> {
    let mut shell = Shell::new(&VaultName::new("diary".into()).unwrap());
    let words = crate::screens::shell::parse::words(line).unwrap();
    let opened = run(notes, &words, &mut shell, &mut Settings::default());
    assert!(opened.is_none() || line == "search");
    let mut grid = Grid::new(80, 40);
    shell.draw(&mut grid);
    // The output rows: the prompt follows them (decision 0049), so it
    // is left out by its text, not by its row.
    (0..40)
        .map(|y| {
            (0..80)
                .map(|x| grid.cell(x, y).unwrap().symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .filter(|row| !row.is_empty() && row != "crystal:diary>")
        .collect()
}

#[test]
fn ls_shows_a_tree() {
    assert_eq!(
        output(&sample(), "ls"),
        [
            "home/",
            "  ideas · markdown",
            "work/",
            "  projects/",
            "    Roadmap · markdown",
            "  meeting 2026-11-07 · markdown",
            "ideas · markdown",
            "todo · text"
        ]
    );
    assert_eq!(
        output(&sample(), "ls WORK"),
        [
            "projects/",
            "  Roadmap · markdown",
            "meeting 2026-11-07 · markdown"
        ]
    );
    assert_eq!(
        output(&sample(), "ls work/projects/"),
        ["Roadmap · markdown"]
    );
    assert_eq!(
        output(&sample(), "ls nowhere"),
        ["No folder with that name."]
    );
    assert_eq!(output(&notes(vec![]), "ls"), ["No notes yet."]);
}

/// `search --tags` lists tags as a tree; with a tag, its notes (a
/// parent's too), or else the tags holding it; `ls #TAG` points there
/// (decision 0087).
#[test]
fn search_tags() {
    assert_eq!(
        output(&sample(), "search --tags"),
        [
            "#crystal  1",
            "#Home  1",
            "#idea  1",
            "  #idea/sub  1",
            "#Work  2"
        ]
    );
    let tagged = [
        "work/meeting 2026-11-07 · markdown",
        "work/projects/Roadmap · markdown",
    ];
    assert_eq!(output(&sample(), "search --tags #work"), tagged);
    assert_eq!(output(&sample(), "search --tags WORK"), tagged);
    assert_eq!(
        output(&sample(), "search --tags idea"),
        ["ideas · markdown"]
    );
    assert_eq!(
        output(&sample(), "search --tags de"),
        [
            "No such tag; tags holding it:",
            "#idea  1",
            "  #idea/sub  1"
        ]
    );
    assert_eq!(output(&sample(), "search --tags nope"), ["No such tag."]);
    assert_eq!(output(&notes(vec![]), "search --tags"), ["No tags yet."]);
    assert_eq!(
        output(&sample(), "ls #work"),
        ["ls shows folders; for a tag: search --tags TAG"]
    );
}

/// `search --linked`: both ways, Markdown links too, once each.
#[test]
fn search_linked() {
    let n = notes(vec![
        note(1, "", "hub", "[[a]] [b](b.md) [[a]] [[gone]]"),
        note(2, "", "a", "[[hub]]"),
        note(3, "", "b", ""),
        note(4, "x", "c", "[back](../hub.md)"),
    ]);
    assert_eq!(
        output(&n, "search --linked hub"),
        [
            "Outgoing links  2",
            "  a · markdown",
            "  b · markdown",
            "Backlinks  2",
            "  a · markdown",
            "  x/c · markdown"
        ]
    );
    assert_eq!(
        output(&n, "search --linked b"),
        [
            "Outgoing links  0",
            "  none",
            "Backlinks  1",
            "  hub · markdown"
        ]
    );
    assert_eq!(
        output(&n, "search --linked nope"),
        ["No note with that name (try search)."]
    );
    assert_eq!(
        output(&n, "search --linked"),
        ["A value is missing: search --linked NAME"]
    );
}

/// `search` alone opens the screen; every other search names its kind
/// with a flag, each flag once with one value (decision 0092).
#[test]
fn search_flags() {
    let mut shell = Shell::new(&VaultName::new("diary".into()).unwrap());
    let words = crate::screens::shell::parse::words("search").unwrap();
    let opened = run(&sample(), &words, &mut shell, &mut Settings::default());
    assert!(matches!(opened, Some(Open::Search)));
    for (line, said) in [
        (
            "search --frob x",
            "unknown option --frob: search --text, --tags or --linked",
        ),
        (
            "search plan",
            "Which kind? search --text TEXT, --tags TAG or --linked NAME",
        ),
        (
            "search plan --tags work",
            "Which kind? search --text TEXT, --tags TAG or --linked NAME",
        ),
        (
            "search --text plan for",
            "One word per flag: quote words with spaces (--text \"two words\").",
        ),
        (
            "search --text a --tags work --text b",
            "Each flag once per search: search --text TEXT",
        ),
        ("search --text", "A value is missing: search --text TEXT"),
        (
            "search --text \" \"",
            "A value is missing: search --text TEXT",
        ),
        (
            "search --linked a --tags",
            "A value is missing: search --tags TAG",
        ),
        (
            "search --tags --text plan",
            "A value is missing: search --tags TAG",
        ),
    ] {
        assert_eq!(output(&sample(), line), [said], "{line}");
    }
    assert_eq!(
        output(&sample(), "search --text --tags"),
        ["A value is missing: search --text TEXT"],
        "a flag is never a value"
    );
    assert_eq!(
        output(&sample(), "search --text --frob"),
        ["Nothing found."],
        "any other word is"
    );
    for gone in ["find x", "tags", "view roadmap"] {
        assert!(
            output(&sample(), gone)[0].starts_with("unknown command"),
            "{gone}"
        );
    }
}

/// Every filter given must match (decision 0092): one list by shown
/// name, matching lines under each note when text was asked.
#[test]
fn search_combines_filters() {
    assert_eq!(
        output(&sample(), "search --tags work --text plan"),
        [
            "work/projects/Roadmap · markdown",
            "  Plan for #Work and #crystal."
        ]
    );
    assert_eq!(
        output(&sample(), "search --text \"about #WORK\" --tags #work"),
        [
            "work/meeting 2026-11-07 · markdown",
            "  Notes about #work, #2026 is not a tag."
        ],
        "any order, `#` or not"
    );
    assert_eq!(
        output(&sample(), "search --linked ideas --tags work"),
        ["work/projects/Roadmap · markdown"],
        "names only without text"
    );
    assert_eq!(
        output(&sample(), "search --linked ideas --tags home"),
        ["Nothing found."]
    );
    assert_eq!(
        output(&sample(), "search --tags nope --text plan"),
        ["No such tag."]
    );
    assert_eq!(
        output(&sample(), "search --text plan --linked nope"),
        ["No note with that name (try search)."]
    );
}

#[test]
fn search_shows_matching_lines() {
    let found = output(&sample(), "search --text \"plan FOR\"");
    assert_eq!(
        found,
        [
            "work/projects/Roadmap · markdown",
            "  Plan for #Work and #crystal."
        ]
    );
    let found = output(&sample(), "search --text IDEAS");
    assert_eq!(
        found,
        [
            "home/ideas · markdown",
            "  Other ideas, #Home.",
            "ideas · markdown",
            "work/projects/Roadmap · markdown",
            "  See [[ideas]]."
        ],
        "by shown name"
    );
    assert_eq!(output(&sample(), "search --text qqq"), ["Nothing found."]);
}

/// A hit in a `[!secret]` callout's body shows as `[secret]` (MD11);
/// its title, a text note's line and text outside it as written.
#[test]
fn search_hides_hits_in_secrets() {
    let n = notes(vec![
        note(
            1,
            "",
            "bank",
            "> [!secret] the key\n> key 4321\n> more key\n\npin key\n",
        ),
        note(2, "", "plain.txt", "> [!secret] x\n> key 9876"),
    ]);
    let found = output(&n, "search --text key");
    assert_eq!(
        found,
        [
            "bank · markdown",
            "  > [!secret] the key",
            "  [secret]",
            "  pin key",
            "plain · text",
            "  > key 9876",
        ]
    );
    assert!(!found.concat().contains("4321"));
    assert_eq!(
        output(&n, "search --text 4321"),
        ["bank · markdown", "  [secret]"]
    );
    let tagged = notes(vec![note(
        1,
        "",
        "bank",
        "#money\n> [!secret] pin\n> 4321\n",
    )]);
    assert_eq!(
        output(&tagged, "search --text 4321 --tags money"),
        ["bank · markdown", "  [secret]"],
        "combined too"
    );
}

#[test]
fn search_is_bounded_and_snips_long_lines() {
    let long = format!("{}needle{}", "a".repeat(500), "b".repeat(500));
    let many: Vec<_> = (0..200u8)
        .map(|i| {
            note(
                i,
                "",
                &format!("n{i}"),
                &format!("needle\nneedle\nneedle\nneedle\n{long}"),
            )
        })
        .collect();
    let mut shell = Shell::new(&VaultName::new("diary".into()).unwrap());
    let words = crate::screens::shell::parse::words("search --text needle").unwrap();
    run(&notes(many), &words, &mut shell, &mut Settings::default());
    // Each note: its name and at most 3 lines; exactly 100 lines in
    // all, then one line saying more were not shown.
    let shown = shell.output_len();
    let names = search::MAX_LINES.div_ceil(search::MAX_LINES_PER_NOTE);
    assert_eq!(shown, search::MAX_LINES + names + 1);
}

/// The shown name finds a text note without its `.txt`; a Markdown
/// note of that name comes first, and `.txt` typed still works
/// (decision 0038).
#[test]
fn shown_names_find_text_notes() {
    let n = notes(vec![
        note(1, "work", "todo.txt", ""),
        note(2, "", "plan", ""),
        note(3, "", "plan.txt", ""),
    ]);
    let mut shell = Shell::new(&VaultName::new("diary".into()).unwrap());
    let mut open = |line: &str| {
        run(
            &n,
            &crate::screens::shell::parse::words(line).unwrap(),
            &mut shell,
            &mut Settings::default(),
        )
    };
    assert!(matches!(open("edit work/todo"), Some(Open::Edit(0))));
    assert!(matches!(open("edit TODO"), Some(Open::Edit(0))));
    assert!(matches!(open("edit work/todo.txt"), Some(Open::Edit(0))));
    assert!(matches!(open("edit plan"), Some(Open::Edit(1))));
    assert!(matches!(open("edit plan.txt"), Some(Open::Edit(2))));
    assert!(matches!(open("rm work/todo"), Some(Open::Remove(0))));
    assert!(open("rm work/todo.txt.txt").is_none());
}

/// `edit` finds a note as `rm` does; a missing one is offered for
/// creation when its name follows the rules and no note has it, typed
/// without `.txt` (decision 0038).
#[test]
fn edit_opens_or_offers_to_create() {
    let n = sample();
    let mut shell = Shell::new(&VaultName::new("diary".into()).unwrap());
    let mut open = |line: &str| {
        run(
            &n,
            &crate::screens::shell::parse::words(line).unwrap(),
            &mut shell,
            &mut Settings::default(),
        )
    };
    assert!(matches!(open("edit roadmap"), Some(Open::Edit(0))));
    match open("edit work/fresh idea") {
        Some(Open::Create { folder, title }) => {
            assert_eq!((folder.as_str(), title.as_str()), ("work", "fresh idea"));
        }
        _ => panic!("edit refused a good name"),
    }
    assert!(matches!(
        open("edit Linux Kernel"),
        Some(Open::Create { .. })
    ));
    assert_eq!(
        output(&sample(), "edit plain.txt"),
        ["No note with that name. New notes are Markdown: leave out .txt."]
    );
    assert!(output(&sample(), "edit a:b")[0].starts_with("Not a valid name: "));
    assert!(output(&sample(), "edit bad/")[0].starts_with("Not a valid name: "));
    // A leading `/` is an empty folder, not the top level.
    for line in ["edit /x", "edit //x", "mv roadmap /x"] {
        assert!(
            output(&sample(), line)[0].starts_with("Not a valid name: "),
            "{line}"
        );
    }
    assert_eq!(
        output(&sample(), "edit"),
        ["Which note? (edit NAME; a missing one is created)"]
    );
    assert_eq!(
        output(&sample(), "new x"),
        ["unknown command: new (type help)"]
    );
}

proptest::proptest! {
    /// A name `edit` offers to create is the name typed: folder and
    /// title join back to it exactly (found by review: `/x` became `x`).
    #[test]
    fn edit_keeps_the_name_as_typed(name in "[a/ .]{1,12}") {
        let mut shell = Shell::new(&VaultName::new("diary".into()).unwrap());
        let words = [Zeroizing::new("edit".to_owned()), Zeroizing::new(name.clone())];
        if let Some(Open::Create { folder, title }) = run(&sample(), &words, &mut shell, &mut Settings::default()) {
            let joined = if folder.is_empty() {
                title.to_string()
            } else {
                format!("{}/{}", folder.as_str(), title.as_str())
            };
            proptest::prop_assert_eq!(joined, name);
        }
    }
}

/// `mv` needs two names, a note for the first and a free, valid name
/// for the second (the same note in another case is fine); `rm` finds
/// its note by name.
#[test]
fn mv_and_rm_check_their_names() {
    let n = sample();
    let mut shell = Shell::new(&VaultName::new("diary".into()).unwrap());
    let mut open = |line: &str| {
        run(
            &n,
            &crate::screens::shell::parse::words(line).unwrap(),
            &mut shell,
            &mut Settings::default(),
        )
    };
    match open("mv roadmap \"work/plans/Road map\"") {
        Some(Open::Move {
            note: 0,
            folder,
            title,
        }) => assert_eq!(
            (folder.as_str(), title.as_str()),
            ("work/plans", "Road map")
        ),
        _ => panic!("mv refused a good name"),
    }
    assert!(matches!(
        open("mv work/projects/Roadmap work/projects/ROADMAP"),
        Some(Open::Move { note: 0, .. })
    ));
    assert!(matches!(open("rm roadmap"), Some(Open::Remove(0))));
    assert!(open("rm nope").is_none());
    assert_eq!(
        output(&sample(), "mv roadmap ideas"),
        ["A note with that name exists already."]
    );
    assert_eq!(
        output(&sample(), "mv roadmap work/projects/Roadmap"),
        ["That is its name already."]
    );
    assert!(output(&sample(), "mv roadmap a:b")[0].starts_with("Not a valid name: "));
    assert!(output(&sample(), "mv roadmap")[0].starts_with("mv OLD NEW"));
}

/// `mv` keeps the type (decision 0038): a text note keeps its hidden
/// `.txt`, a typed `.txt` is refused, and no rename makes two notes
/// show the same name.
#[test]
fn mv_keeps_the_type() {
    let n = || {
        notes(vec![
            note(1, "", "todo.txt", ""),
            note(2, "", "plan", ""),
            note(3, "work", "ideas", ""),
        ])
    };
    let moved = |line: &str| {
        let mut shell = Shell::new(&VaultName::new("diary".into()).unwrap());
        match run(
            &n(),
            &crate::screens::shell::parse::words(line).unwrap(),
            &mut shell,
            &mut Settings::default(),
        ) {
            Some(Open::Move {
                note,
                folder,
                title,
            }) => Some((note, format!("{}|{}", folder.as_str(), title.as_str()))),
            _ => None,
        }
    };
    assert_eq!(moved("mv todo done"), Some((0, "|done.txt".to_owned())));
    assert_eq!(
        moved("mv todo work/Todo"),
        Some((0, "work|Todo.txt".to_owned()))
    );
    assert_eq!(moved("mv todo TODO"), Some((0, "|TODO.txt".to_owned())));
    assert_eq!(
        moved("mv plan \"my plan\""),
        Some((1, "|my plan".to_owned()))
    );
    let said = |line: &str| output(&n(), line);
    assert_eq!(
        said("mv todo done.txt"),
        ["Leave out .txt: mv cannot change a note's type."]
    );
    assert_eq!(
        said("mv plan plan.txt"),
        ["Leave out .txt: mv cannot change a note's type."]
    );
    assert_eq!(said("mv todo todo"), ["That is its name already."]);
    // A Markdown `todo` beside the text `todo`, and the reverse.
    assert_eq!(
        said("mv plan todo"),
        ["A note with that name exists already."]
    );
    assert_eq!(
        said("mv todo plan"),
        ["A note with that name exists already."]
    );
    assert!(said(&format!("mv todo {}", "x".repeat(252)))[0].starts_with("Not a valid name: "));
}

#[test]
fn rm_resolves_names_and_links_lists_broken_ones() {
    let n = sample();
    let mut shell = Shell::new(&VaultName::new("diary".into()).unwrap());
    let mut rm = |line: &str| match run(
        &n,
        &crate::screens::shell::parse::words(line).unwrap(),
        &mut shell,
        &mut Settings::default(),
    ) {
        Some(Open::Remove(note)) => Some(note),
        _ => None,
    };
    assert_eq!(rm("rm roadmap"), Some(0));
    assert_eq!(rm("rm \"work/meeting 2026-11-07\""), Some(1));
    assert_eq!(rm("rm ideas"), Some(2), "a full name wins");
    assert_eq!(rm("rm nope"), None);
    assert_eq!(rm("copy roadmap"), None, "no copy command");
    assert_eq!(
        output(&sample(), "rm nope"),
        ["No note with that name (try search)."]
    );
    assert_eq!(output(&sample(), "rm"), ["Which note? (rm NAME)"]);
    let twice = notes(vec![note(1, "a", "x", ""), note(2, "b", "x", "")]);
    assert_eq!(
        output(&twice, "rm x"),
        [
            "More than one note has that title; which one?",
            "  a/x · markdown",
            "  b/x · markdown"
        ]
    );
    assert_eq!(output(&sample(), "links"), ["No broken links."]);
    let broken = notes(vec![note(
        1,
        "",
        "a",
        "[[missing]] [[a#Nowhere]] [m](My%20gone.md) ![p](pic.png) [e](%1B%5D0%3Bt%07)",
    )]);
    assert_eq!(
        output(&broken, "links"),
        [
            "a: [[missing]] no note with that name",
            "a: [[a#Nowhere]] that note has no such heading",
            "a: (My gone.md) no note with that name",
            // A decoded escape is spelled out, never sent.
            "a: (<U+001B>]0;t<U+0007>) no note with that name"
        ]
    );
}

#[test]
fn set_shows_and_changes_settings() {
    let n = sample();
    assert_eq!(output(&n, "set"), ["readable_line_length 105"]);
    assert_eq!(
        output(&n, "set readable_line_length off"),
        ["readable_line_length off"]
    );
    assert_eq!(
        output(&n, "set readable_line_length 80"),
        ["readable_line_length takes 105 to 305 columns, or off"]
    );
    assert_eq!(
        output(&n, "set width 120"),
        ["no such setting (set alone lists them)"]
    );
    for line in ["set readable_line_length", "set a b c"] {
        assert_eq!(
            output(&n, line),
            ["usage: set NAME VALUE, or set alone to show the settings"]
        );
    }
    // Kept from one command to the next; a refused value changes
    // nothing.
    let mut shell = Shell::new(&VaultName::new("diary".into()).unwrap());
    let mut settings = Settings::default();
    for line in [
        "set readable_line_length 200",
        "set readable_line_length 99",
    ] {
        let words = crate::screens::shell::parse::words(line).unwrap();
        assert!(run(&n, &words, &mut shell, &mut settings).is_none());
    }
    assert_eq!(settings.readable, Some(200));
}

#[test]
fn unknown_commands() {
    assert_eq!(
        output(&sample(), "frob x"),
        ["unknown command: frob (type help)"]
    );
}
