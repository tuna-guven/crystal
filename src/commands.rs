//! The shell's vault commands (decision 0033): `ls`, `search` (decision
//! 0087), `links`, `set` (the settings, kept in memory, decision 0078),
//! and the ones that leave the shell: `search` alone (the search screen)
//! and `edit` (the editor, decision 0045, which also creates a missing
//! note, decision 0038). Each writes its answer into the shell's
//! scrollback, which sanitizes it; every line holding note text is built
//! in a zeroizing buffer of its final size.

use zeroize::Zeroizing;

use crate::md::render::{Kind as Type, shown};
use crate::model::name::{check_folder, check_segment, unique_key};
use crate::notes::{Form, Found, Notes, TagEntry, cmp_ci};
use crate::search::{self, Kind, Needle, Snip, cmp_shown, note_named};
use crate::settings::Settings;
use crate::shell::{ERROR_STYLE, Shell};
use crate::ui::grid::{Color, Mods, Style};

const FOLDER_STYLE: Style = Style::PLAIN.fg(Color::Blue).mods(Mods::BOLD);
const NAME_STYLE: Style = Style::PLAIN.fg(Color::Cyan);
const QUIET: Style = Style::PLAIN.mods(Mods::DIM);
const HEADING_STYLE: Style = Style::PLAIN.mods(Mods::BOLD);

/// What a command hands over to, leaving the shell.
pub enum Open {
    /// `search` alone: the search screen (decision 0087).
    Search,
    /// `edit NAME`: a Markdown note opens live (decision 0045).
    Edit(usize),
    /// `edit` of a note that does not exist yet: its name passed the
    /// vault's rules. The caller asks "Create it?"; a new note is Markdown.
    Create {
        folder: Zeroizing<String>,
        title: Zeroizing<String>,
    },
    /// `mv`: the note and its new name, which passed the vault's rules.
    Move {
        note: usize,
        folder: Zeroizing<String>,
        title: Zeroizing<String>,
    },
    /// `rm`: the note to delete, once the user confirms.
    Remove(usize),
}

/// Runs `words` (the first is the command); unknown commands are reported.
/// Returns where to go when the command was `search` alone, `edit`, `mv`
/// or `rm`.
/// `set` changes `settings`.
pub fn run(
    notes: &Notes,
    words: &[Zeroizing<String>],
    shell: &mut Shell,
    settings: &mut Settings,
) -> Option<Open> {
    let args: Vec<&str> = words.iter().skip(1).map(|w| w.as_str()).collect();
    let rest = joined(&args);
    match words.first().map(|w| w.as_str()) {
        Some("ls") => ls(notes, &args, shell),
        Some("search") => return search(notes, &args, shell),
        Some("links") => links(notes, shell),
        Some("set") => set(settings, &args, shell),
        Some("edit") => return edit(notes, &args, shell),
        Some("mv") => return mv(notes, &args, shell),
        Some("rm") => return lookup(notes, &rest, "rm NAME", shell).map(Open::Remove),
        Some(other) => say(
            shell,
            &["unknown command: ", other, " (type help)"],
            ERROR_STYLE,
        ),
        None => {}
    }
    None
}

/// `edit NAME`: the note NAME names; when there is none, a name that
/// follows the vault's rules (`FOLDER/TITLE` or `TITLE`) for a note to
/// create, once the user answers (decision 0038). New notes are Markdown,
/// so a name ending in `.txt` is refused. A bare title that one note has
/// opens that note, so a new top-level note cannot take a title that a
/// note in a folder has alone (create it under another name, then `mv`).
fn edit(notes: &Notes, args: &[&str], shell: &mut Shell) -> Option<Open> {
    let name = joined(args);
    let name = name.as_str();
    if name.is_empty() {
        shell.print(
            "Which note? (edit NAME; a missing one is created)",
            ERROR_STYLE,
        );
        return None;
    }
    match note_named(notes, name) {
        Found::One(note) => Some(Open::Edit(note)),
        Found::Ambiguous(list) => {
            ambiguous(notes, list, shell);
            None
        }
        Found::None if shown(name).1 == Type::Plain => {
            shell.print(
                "No note with that name. New notes are Markdown: leave out .txt.",
                ERROR_STYLE,
            );
            None
        }
        Found::None => {
            let (folder, title) = free_name(notes, name, None, shell)?;
            Some(Open::Create { folder, title })
        }
    }
}

/// `mv OLD NEW`: the note OLD names, and a free name NEW (the same note in
/// another case is fine).
fn mv(notes: &Notes, args: &[&str], shell: &mut Shell) -> Option<Open> {
    let [old, new] = args else {
        shell.print(
            "mv OLD NEW (quote a name with spaces: mv \"old name\" \"new name\")",
            ERROR_STYLE,
        );
        return None;
    };
    let note = lookup(notes, old, "mv OLD NEW", shell)?;
    // The type stays (decision 0038): NEW is a shown name, and a text
    // note keeps its hidden `.txt`.
    if shown(new).1 == Type::Plain {
        shell.print(
            "Leave out .txt: mv cannot change a note's type.",
            ERROR_STYLE,
        );
        return None;
    }
    let kind = shown(notes.name(note)).1;
    let mut stored = Zeroizing::new(String::with_capacity(new.len() + 4));
    stored.push_str(new);
    if kind == Type::Plain {
        stored.push_str(".txt");
    }
    if notes.name(note) == stored.as_str() {
        shell.print("That is its name already.", ERROR_STYLE);
        return None;
    }
    let (folder, title) = free_name(notes, &stored, Some(note), shell)?;
    // No two notes may show the same name: `todo` beside `todo.txt`.
    let mut twin = Zeroizing::new(String::with_capacity(title.len() + 4));
    match kind {
        Type::Plain => twin.push_str(shown(&title).0),
        Type::Markdown => {
            twin.push_str(&title);
            twin.push_str(".txt");
        }
    }
    if notes.exists(&folder, &twin) {
        shell.print("A note with that name exists already.", ERROR_STYLE);
        return None;
    }
    Some(Open::Move {
        note,
        folder,
        title,
    })
}

/// `name` split into folder and title, if it follows the vault's rules and
/// no note other than `except` has it, ignoring case.
fn free_name(
    notes: &Notes,
    name: &str,
    except: Option<usize>,
    shell: &mut Shell,
) -> Option<(Zeroizing<String>, Zeroizing<String>)> {
    let (folder, title) = name.rsplit_once('/').unwrap_or(("", name));
    // check_folder takes "" for the top level, but in `/x` the `/` promises
    // a folder: refuse it rather than make the top-level `x`.
    let checked = if name.starts_with('/') {
        check_segment(folder)
    } else {
        check_folder(folder)
    };
    if let Err(e) = checked.and_then(|()| check_segment(title)) {
        say(shell, &["Not a valid name: ", &e.to_string()], ERROR_STYLE);
        return None;
    }
    let is_except = except.is_some_and(|note| {
        let n = notes.note(note);
        unique_key(folder, title) == unique_key(n.folder.as_str(), n.title.as_str())
    });
    if notes.exists(folder, title) && !is_except {
        shell.print("A note with that name exists already.", ERROR_STYLE);
        return None;
    }
    Some((
        Zeroizing::new(folder.to_owned()),
        Zeroizing::new(title.to_owned()),
    ))
}

/// The note `name` names, or why there is none; `usage` says how the
/// command is typed, when no name was given.
fn lookup(notes: &Notes, name: &str, usage: &str, shell: &mut Shell) -> Option<usize> {
    if name.is_empty() {
        say(shell, &["Which note? (", usage, ")"], ERROR_STYLE);
        return None;
    }
    match note_named(notes, name) {
        Found::One(index) => Some(index),
        Found::None => {
            shell.print("No note with that name (try search).", ERROR_STYLE);
            None
        }
        Found::Ambiguous(list) => {
            ambiguous(notes, list, shell);
            None
        }
    }
}

/// The notes a bare title could mean.
fn ambiguous(notes: &Notes, list: Vec<usize>, shell: &mut Shell) {
    shell.print("More than one note has that title; which one?", ERROR_STYLE);
    for index in list {
        named(shell, "  ", notes.name(index), Style::PLAIN);
    }
}

/// `links`: every `[[link]]` that leads nowhere, and why.
fn links(notes: &Notes, shell: &mut Shell) {
    let broken = notes.broken_links();
    if broken.is_empty() {
        shell.print("No broken links.", QUIET);
    }
    for (from, link, why) in broken {
        // As written: `[[target]]`, or a Markdown link's `(path)`.
        let (open, close) = match link.form {
            Form::Wiki => (": [[", "]] "),
            Form::Markdown => (": (", ") "),
        };
        say(
            shell,
            &[
                shown(notes.name(from)).0,
                open,
                link.target.as_str(),
                close,
                why.describe(),
            ],
            Style::PLAIN,
        );
    }
}

/// `set` shows the settings; `set NAME VALUE` changes one, then shows
/// them. They hold no note text.
fn set(settings: &mut Settings, args: &[&str], shell: &mut Shell) {
    let result = match args {
        [] => Ok(()),
        [name, value] => settings.set(name, value),
        _ => Err("usage: set NAME VALUE, or set alone to show the settings"),
    };
    match result {
        Ok(()) => {
            for line in settings.shown() {
                shell.print(&line, Style::PLAIN);
            }
        }
        Err(message) => shell.print(message, ERROR_STYLE),
    }
}

/// Prints `parts` as one line, built at its final size.
fn say(shell: &mut Shell, parts: &[&str], style: Style) {
    let mut line = Zeroizing::new(String::with_capacity(parts.iter().map(|p| p.len()).sum()));
    for part in parts {
        line.push_str(part);
    }
    shell.print(&line, style);
}

/// `prefix` and a note's shown name (without the `.txt` of a text note),
/// its type dimmed after it: `Linux Kernel · markdown` (decision 0038).
fn named(shell: &mut Shell, prefix: &str, name: &str, style: Style) {
    let (name, kind) = shown(name);
    let mut line = Zeroizing::new(String::with_capacity(prefix.len() + name.len()));
    line.push_str(prefix);
    line.push_str(name);
    shell.print_labeled(&line, style, kind.label());
}

/// A folder in the tree `ls` shows.
struct Dir<'a> {
    name: &'a str,
    dirs: Vec<Dir<'a>>,
    notes: Vec<&'a str>,
}

impl<'a> Dir<'a> {
    fn new(name: &'a str) -> Self {
        Self {
            name,
            dirs: Vec::new(),
            notes: Vec::new(),
        }
    }

    fn insert(&mut self, mut segments: std::str::Split<'a, char>, title: &'a str) {
        match segments.next() {
            None => self.notes.push(title),
            Some(segment) => {
                let at = match self
                    .dirs
                    .iter()
                    .position(|d| cmp_ci(d.name, segment).is_eq())
                {
                    Some(at) => at,
                    None => {
                        self.dirs.push(Dir::new(segment));
                        self.dirs.len() - 1
                    }
                };
                self.dirs[at].insert(segments, title);
            }
        }
    }

    fn sort(&mut self) {
        self.dirs.sort_by(|a, b| cmp_ci(a.name, b.name));
        self.notes.sort_by(|a, b| cmp_shown(a, b));
        for dir in &mut self.dirs {
            dir.sort();
        }
    }

    /// The folder at `path` (case-insensitive), if any.
    fn find(&self, path: &str) -> Option<&Dir<'a>> {
        let mut dir = self;
        for segment in path.split('/').filter(|s| !s.is_empty()) {
            dir = dir.dirs.iter().find(|d| {
                d.name
                    .chars()
                    .flat_map(char::to_lowercase)
                    .eq(segment.chars().flat_map(char::to_lowercase))
            })?;
        }
        Some(dir)
    }

    /// Folders first, then notes, two spaces of indent per level. Depth is
    /// bounded by the name rules (32 levels).
    fn print(&self, depth: usize, shell: &mut Shell) {
        let indent = &"                                                                "
            [..(2 * depth).min(64)];
        for dir in &self.dirs {
            say(shell, &[indent, dir.name, "/"], FOLDER_STYLE);
            dir.print(depth + 1, shell);
        }
        for note in &self.notes {
            named(shell, indent, note, Style::PLAIN);
        }
    }
}

/// `ls`, `ls FOLDER`.
fn ls(notes: &Notes, args: &[&str], shell: &mut Shell) {
    if notes.len() == 0 {
        shell.print("No notes yet.", QUIET);
        return;
    }
    // `ls #TAG` went to `search --tags` (decision 0087).
    if args.first().is_some_and(|a| a.starts_with('#')) {
        shell.print(
            "ls shows folders; for a tag: search --tags TAG",
            ERROR_STYLE,
        );
        return;
    }
    let mut root = Dir::new("");
    for index in 0..notes.len() {
        let note = notes.note(index);
        let folder = note.folder.as_str();
        let segments = if folder.is_empty() {
            "".split('/')
        } else {
            folder.split('/')
        };
        let mut segments = segments;
        if folder.is_empty() {
            // `"".split('/')` yields one empty segment: skip it.
            segments.next();
        }
        root.insert(segments, note.title.as_str());
    }
    root.sort();
    match args.first() {
        None => root.print(0, shell),
        Some(path) => match root.find(path) {
            Some(dir) => dir.print(0, shell),
            None => shell.print("No folder with that name.", ERROR_STYLE),
        },
    }
}

/// Tags as a tree, a nested tag indented under its parent (LK7), each
/// with how many notes have it or a tag below it.
fn print_tags(tags: &[&TagEntry], shell: &mut Shell) {
    for tag in tags {
        let count = tag.notes.len().to_string();
        let depth = tag.shown.matches('/').count().min(8);
        let indent = &"                "[..depth * 2];
        say(shell, &[indent, "#", &tag.shown, "  ", &count], NAME_STYLE);
    }
}

/// The arguments joined by spaces, in a wiped buffer sized once (they
/// can be note text: a search for a line of a note).
fn joined(args: &[&str]) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(
        args.iter().map(|a| a.len() + 1).sum(),
    ));
    for (i, arg) in args.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(arg);
    }
    out
}

/// `search`: alone, the search screen; `search TEXT` (or `--text
/// TEXT`), `search --tags [TAG]` and `search --linked NAME` print into the
/// shell. One kind per search (decision 0087): after `--text` every word
/// is text, but a flag among the words of another search is refused.
fn search(notes: &Notes, args: &[&str], shell: &mut Shell) -> Option<Open> {
    let (kind, explicit, rest) = match args {
        [] => return Some(Open::Search),
        [flag, rest @ ..] if flag.starts_with("--") => match Kind::from_flag(flag) {
            Some(kind) => (kind, true, rest),
            None => {
                say(
                    shell,
                    &[
                        "unknown option ",
                        flag,
                        ": search --text, --tags or --linked",
                    ],
                    ERROR_STYLE,
                );
                return None;
            }
        },
        _ => (Kind::Text, false, args),
    };
    let literal = explicit && kind == Kind::Text;
    if !literal && rest.iter().any(|w| Kind::from_flag(w).is_some()) {
        shell.print(
            "One kind per search: --text, --tags or --linked.",
            ERROR_STYLE,
        );
        return None;
    }
    let query = joined(rest);
    match kind {
        Kind::Text => search_text(notes, &query, shell),
        Kind::Tags => search_tags(notes, &query, shell),
        Kind::Linked => search_linked(notes, &query, shell),
    }
    None
}

/// `search TEXT`: every note whose name or text holds TEXT, ignoring case,
/// with its matching lines; a line in a `[!secret]` callout is `[secret]`.
fn search_text(notes: &Notes, query: &str, shell: &mut Shell) {
    let needle = Needle::new(query.trim());
    if needle.is_empty() {
        shell.print("search for what? (search TEXT)", ERROR_STYLE);
        return;
    }
    let found = search::text(notes, &needle);
    if found.hits.is_empty() {
        shell.print("Nothing found.", QUIET);
    }
    for hit in &found.hits {
        named(shell, "", notes.name(hit.note), NAME_STYLE);
        let body = notes.note(hit.note).body.as_str();
        for snip in &hit.lines {
            let line = match snip {
                Snip::Line { shown, .. } => body.get(shown.clone()).unwrap_or(""),
                Snip::Secret => "[secret]",
            };
            say(shell, &["  ", line], Style::PLAIN);
        }
    }
    if found.more {
        shell.print("(more not shown; narrow the search)", QUIET);
    }
}

/// `search --tags`: every tag; `search --tags TAG`: the notes with TAG or
/// a tag below it, or else the tags holding TAG.
fn search_tags(notes: &Notes, query: &str, shell: &mut Shell) {
    let query = query.trim();
    let tag = query.strip_prefix('#').unwrap_or(query);
    if tag.is_empty() {
        let tags = notes.tags();
        if tags.is_empty() {
            shell.print("No tags yet.", QUIET);
        }
        print_tags(&tags, shell);
        return;
    }
    let tagged = search::tagged(notes, tag);
    for &note in &tagged {
        named(shell, "", notes.name(note), Style::PLAIN);
    }
    if !tagged.is_empty() {
        return;
    }
    let near = search::tags(notes, &Needle::new(tag));
    if near.is_empty() {
        shell.print("No such tag.", QUIET);
    } else {
        shell.print("No such tag; tags holding it:", QUIET);
        print_tags(&near, shell);
    }
}

/// `search --linked NAME`: the notes NAME links to and those linking to
/// it, wiki and Markdown links alike (Obsidian's local graph, one step).
fn search_linked(notes: &Notes, name: &str, shell: &mut Shell) {
    let Some(note) = lookup(notes, name.trim(), "search --linked NAME", shell) else {
        return;
    };
    let linked = search::linked(notes, note);
    for (title, list) in [("Outgoing links", &linked.to), ("Backlinks", &linked.from)] {
        say(
            shell,
            &[title, "  ", &list.len().to_string()],
            HEADING_STYLE,
        );
        if list.is_empty() {
            shell.print("  none", QUIET);
        }
        for &to in list {
            named(shell, "  ", notes.name(to), Style::PLAIN);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::tests::{note, notes, sample};
    use crate::shell::Shell;
    use crate::ui::grid::Grid;
    use crate::vault::VaultName;

    /// The output of `line` as text rows (the screen is tall enough).
    fn output(notes: &Notes, line: &str) -> Vec<String> {
        let mut shell = Shell::new(&VaultName::new("diary".into()).unwrap());
        let words = crate::shell::parse::words(line).unwrap();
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
            ["Which note? (search --linked NAME)"]
        );
    }

    /// `search` alone opens the screen; one kind per search; after
    /// `--text` every word is text.
    #[test]
    fn search_flags() {
        let mut shell = Shell::new(&VaultName::new("diary".into()).unwrap());
        let words = crate::shell::parse::words("search").unwrap();
        let opened = run(&sample(), &words, &mut shell, &mut Settings::default());
        assert!(matches!(opened, Some(Open::Search)));
        assert_eq!(
            output(&sample(), "search --frob x"),
            ["unknown option --frob: search --text, --tags or --linked"]
        );
        for line in [
            "search --tags work --text plan",
            "search plan --tags work",
            "search --linked a --tags",
        ] {
            assert_eq!(
                output(&sample(), line),
                ["One kind per search: --text, --tags or --linked."],
                "{line}"
            );
        }
        assert_eq!(
            output(&sample(), "search --text plan --tags"),
            ["Nothing found."],
            "a literal search"
        );
        assert_eq!(
            output(&sample(), "search --text \"plan FOR\""),
            output(&sample(), "search \"plan FOR\"")
        );
        assert_eq!(
            output(&sample(), "search --text"),
            ["search for what? (search TEXT)"]
        );
        for gone in ["find x", "tags", "view roadmap"] {
            assert!(
                output(&sample(), gone)[0].starts_with("unknown command"),
                "{gone}"
            );
        }
    }

    #[test]
    fn search_shows_matching_lines() {
        let found = output(&sample(), "search \"plan FOR\"");
        assert_eq!(
            found,
            [
                "work/projects/Roadmap · markdown",
                "  Plan for #Work and #crystal."
            ]
        );
        let found = output(&sample(), "search IDEAS");
        assert_eq!(
            found,
            [
                "work/projects/Roadmap · markdown",
                "  See [[ideas]].",
                "ideas · markdown",
                "home/ideas · markdown",
                "  Other ideas, #Home."
            ]
        );
        assert_eq!(output(&sample(), "search qqq"), ["Nothing found."]);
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
        let found = output(&n, "search key");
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
        assert_eq!(output(&n, "search 4321"), ["bank · markdown", "  [secret]"]);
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
        let words = crate::shell::parse::words("search needle").unwrap();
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
                &crate::shell::parse::words(line).unwrap(),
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
                &crate::shell::parse::words(line).unwrap(),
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
                &crate::shell::parse::words(line).unwrap(),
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
                &crate::shell::parse::words(line).unwrap(),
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
            &crate::shell::parse::words(line).unwrap(),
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
            let words = crate::shell::parse::words(line).unwrap();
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
}
