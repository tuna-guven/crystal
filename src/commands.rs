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
mod tests;
