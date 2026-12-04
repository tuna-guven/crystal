# Setup

System settings Crystal needs, and how to develop on a hardened host.
Crystal checks these at startup and refuses to run if they are missing.
The first is the kernel: Linux 7.2 or newer with Landlock on (ABI 10;
secureblue ships it), or Crystal refuses to start and names the ABI it
needs ([decision 0077](../decisions.md#0077)).

Root commands below use `run0` (systemd, authorized through polkit) instead
of `sudo`: secureblue ships no SUID `sudo`, which removes a whole class of
SUID privilege-escalation bugs. On other distributions `sudo` works the same.

## Installing

Crystal is a per-user executable in `~/.local/bin`; installing and updating
need no root ([Installation](installation.md)).

Verify a release's signature and hash first ([Installation, Getting a
binary you can trust](installation.md#getting-a-binary-you-can-trust)),
or build it yourself with `packaging/build-release.sh`. Then:

```sh
install -m 0555 crystal ~/.local/bin/crystal
restorecon -Fv ~/.local/bin/crystal   # SELinux: must show crystal_exec_t
```

Check the label with `ls -Z ~/.local/bin/crystal`: it must read
`crystal_exec_t`, or Crystal runs outside its SELinux domain. `-F` is
needed: the default label of `~/.local/bin`, `home_bin_t`, is a
*customizable type*, which a plain `restorecon` silently leaves alone.

**The SELinux module** (once, and after each change to
`packaging/selinux/`; [Sandboxing, section 7](../design/sandboxing.md)).
Build it as yourself in a scratch directory, install it as root, then
relabel:

```sh
mkdir -p /tmp/crystal-selinux && cp packaging/selinux/crystal.{te,fc,if} /tmp/crystal-selinux/
make -C /tmp/crystal-selinux -f /usr/share/selinux/devel/Makefile crystal.pp
run0 semodule -i /tmp/crystal-selinux/crystal.pp
restorecon -RFv ~/.local/bin/crystal ~/.crystal ~/.local/state/crystal
```

While a vault is open, `ps -eZ | grep crystal` shows `crystal_t`.

**Optional: the bubblewrap launcher.** `packaging/crystal-sandboxed.sh NAME`
opens an existing vault inside bwrap, where only the binary, that vault and
the state directory exist, with no network ([Sandboxing, section
8](../design/sandboxing.md)). It runs `~/.local/bin/crystal`, so it needs the
install above; copy it anywhere on your `PATH` if you like. Use `crystal`
directly for `init`, `passwd` and `rm`. The
policy creates `~/.crystal` and `~/.local/state/crystal` itself, but
not missing parents of the state: `~/.local/state` must exist (a normal
desktop session has it).

**Trade-off.** Any program running as you can write to `~/.local/bin`, so
it could replace Crystal with a fake that asks for your passphrase. Every
protection inside Crystal would then protect the fake.

**Optional: make it immutable.** Setting or clearing the immutable flag needs
root, so nothing running as you can overwrite, delete or rename the file:

```sh
run0 chattr +i ~/.local/bin/crystal
lsattr ~/.local/bin/crystal          # shows ----i---------
```

To update: `run0 chattr -i ~/.local/bin/crystal`, then the `install` and
`restorecon` lines above, then `run0 chattr +i ~/.local/bin/crystal`.
Relabel before setting the flag: an immutable file's SELinux label cannot
be changed either.

The flag protects the file, not the directory: `~/.local/bin` itself can
still be renamed and recreated with a fake inside. To close that too, run
`run0 chattr +i ~/.local/bin`; other per-user installs into it then need
the same `chattr -i` / `chattr +i` dance.

**Add an absolute-path alias** to `~/.bashrc`:

```bash
alias crystal="$HOME/.local/bin/crystal"
```

Why: `~/.cargo/bin` or any other directory earlier in `PATH` could hold a
planted `crystal`. Bash checks aliases before `PATH`. This only protects you
if `~/.bashrc` itself cannot be changed without root (mark it immutable too;
check with `lsattr ~/.bashrc`).

## Inherited file descriptors

Crystal refuses to start when the program that launched it left a file
descriptor above 2 open:

```text
crystal: 1 open file descriptor(s) inherited from the program that started Crystal, lowest 5; ...
```

An inherited descriptor would stay usable inside the sandbox (Landlock only
checks files opened after it is applied), and Crystal cannot close a
descriptor it does not own without `unsafe` code. Plain terminal shells do
not leak descriptors; IDE terminals, some launchers and wrapper scripts
sometimes do. Start Crystal from a plain shell, or close the descriptor in
the command: `crystal unlock diary 5>&-`. List what is open with
`ls -l /proc/$$/fd` in the same shell.

## Vaults

Vaults are opened by name: `crystal unlock diary`. Names are 1 to 64 characters
from `A-Z a-z 0-9 - _`, starting with a letter or digit. Every vault lives
in `~/.crystal/NAME`; there is no option to put it elsewhere
and no config file; settings will be kept inside the vault ([On-disk layout](../design/storage.md#on-disk-layout)).

```text
crystal unlock NAME          open the vault NAME (the Crystal shell)
crystal init NAME            create a vault
crystal passwd NAME          change the passphrase (and the vault's key)
crystal rm NAME              delete a vault for good
crystal help
```

`~/.crystal` and every vault in it must be yours and mode 0700, and
none of them may be a symlink. Crystal checks this at
every start and never fixes a mode itself.

Vaults made before Crystal moved them to `~/.crystal` (decision 0095)
are in `~/.local/share/crystal`; they predate the post-quantum key and
no Crystal opens them any more, so that folder can be deleted.

To sync a vault between devices (Syncthing, for example), sync its
directory `~/.crystal/NAME`, or all of `~/.crystal`: the rollback
counters stay in `~/.local/state/crystal`, which is never synced. A vault that arrives on a new
device is opened with `crystal unlock NAME`; the first unlock there pins it and
says so.

Edit a vault on one device at a time and let it sync before you open it
elsewhere. Crystal never merges two versions. If it finds that
`vault.age` changed on disk while you were editing, it refuses to save.
Your edits then exist only in the open editor and are lost when Crystal
closes; reopen the vault to see the other version. The check runs just
before writing, so a file that arrives in that very moment is still
overwritten: that is why one device at a time matters. If Syncthing made a conflict copy
(`vault.sync-conflict-….age`), Crystal refuses to open the vault until
you keep one version and move the other out of the vault directory.

### Creating a vault

```sh
crystal init diary
```

`crystal init` first checks that `~/.crystal/diary` does not
exist yet. Then it shows **the vault's passphrase**, made by Crystal
([decision 0097](../decisions.md#0097)): ten words from the list age
itself draws from, such as
`orbit velvet cable plunge mixed sugar vacant rookie glove tunnel`. It
protects this vault's
`identity.age`, which travels with the vault, so anyone with a copy can
guess offline; 110 random bits put that out of reach. Each vault gets its
own. It is shown once, until you press Enter, for at most 5 minutes;
Esc, or the time running out, creates nothing. It is drawn on the
terminal's alternate screen, which stays out of the scrollback, though
a multiplexer such as tmux may keep a copy in its own history.

When you type it, case does not matter, and the words may be separated
by spaces or hyphens. To open `identity.age` with age or rage, type it
exactly as shown.

**Keep the passphrase in your password manager.** It is the only way into
the vault: there is no recovery code and no reset
([decision 0064](../decisions.md#0064)). A forgotten passphrase loses
the notes on every device, and a backup does not help, since it opens
only with the same passphrase.
Only then is anything created: `~/.crystal` (mode 0700) if
needed, the vault directory (0700) and its three files (0600). If a step
fails, what was created is removed again.

### Changing the passphrase

```sh
crystal passwd diary
```

`crystal passwd` asks for the current passphrase and checks it, then
shows the new one, made by Crystal as at `init` (Esc changes nothing).
If anything fails after that, the message says the passphrase was not
changed: keep the old one, the new one shown is void. It changes both
the passphrase and the key that encrypts the notes
([decision 0065](../decisions.md#0065)). Use it
whenever the passphrase may have been seen or logged: copies of the old
`identity.age`, in a backup or on another device, then open nothing you
save afterwards. Copies of `vault.age` from before still open with the old
passphrase; nothing can take back a copy someone already has.

If it stops halfway (a crash, a full disk), the message says which
passphrase opens the vault now; the vault always opens with one of the
two. On a synced device, wait until both `identity.age` and `vault.age`
have arrived before you unlock there.

### Vaults made before the recovery code was removed

Older vaults hold a fourth file, `identity.backup.age`, which still opens
the vault with the recovery code on your paper. Crystal ignores it, and
`crystal rm` deletes it with the vault. To close that way in, delete it
yourself and destroy the paper:

```sh
rm ~/.crystal/diary/identity.backup.age
```

Copies already in a backup or on another device still open with the old
code until they are gone too.

### Deleting a vault

```sh
crystal rm diary
```

Type the name again to confirm. Deleting is final: there is no trash, and
only a backup can bring the vault back. Files in the vault directory that
Crystal did not make are left alone, and so is the directory then.

### Opening a vault

`crystal unlock NAME` asks for the passphrase at the top left of the
window under a cow that welcomes you ([decision 0058](../decisions.md#0058)),
and again after a wrong one ([decision 0084](../decisions.md#0084)); Esc
quits. It unlocks the vault into the Crystal shell ([decision 0033](../decisions.md#0033)): like a
terminal, it starts at the top, and the prompt follows the output down
the screen ([decision 0049](../decisions.md#0049));
`clear` or Ctrl+L brings it back to the top. Nothing you see there stays in
the terminal's scrollback. Crystal asks the terminal for its background
color and uses light code boxes and selections on a light theme
([decision 0079](../decisions.md#0079)); a theme switched while Crystal
runs shows at once in terminals that report it (Ptyxis does), else after
the next unlock. The shell knows:

| Command | Does |
| --- | --- |
| `ls [FOLDER]` | Notes and folders as a tree (folders first, ignoring case). Each note shows its type dimmed after its name: `Linux Kernel · markdown`, `todo · text`; lists show it the same way; title bars show only the name ([decision 0038](../decisions.md#0038)) |
| `search` | The search panel ([decision 0092](../decisions.md#0092)), at the bottom like "Create it?", growing upward with its results: three fields, Text, Tags and Linked, each as the flag below; Tab and Shift+Tab move between them. A note must match every field you fill in, and the results follow as you type. A Tags or Linked field that names no tag or note yet lists the ones holding what you typed, to pick with Enter; with only Tags or only Linked filled in, it works as that flag alone does. ↑/↓ and PgUp/PgDn choose, Enter opens a note in the editor, Esc returns to the shell. Matches are underlined in bold |
| `search --text TEXT` | Notes whose name or text holds TEXT, ignoring case, with the matching lines (at most 100); a match inside a `> [!secret]` callout shows as `[secret]`, once for the callout ([decision 0081](../decisions.md#0081)). Text with spaces goes in quotes: `search --text "release plan"`. `search TEXT` without a flag is refused |
| `search --tags [TAG]` | Every tag with its count, a nested one indented under its parent, a parent's count the notes with it or a tag below it; with TAG (`#` optional, any case), the notes with it or a tag below it (`#a` finds `#a/b`, as in Obsidian), or else the tags holding TAG ([decision 0082](../decisions.md#0082)) |
| `search --linked NAME` | As Obsidian's local graph, one step: the notes NAME links to (outgoing links) and the notes linking to it (backlinks), `[[links]]` and Markdown links alike, each note once |
| `search --text … --tags … --linked …` | The flags combine, in any order, each once: the notes matching all of them, by name, with the matching lines when `--text` is given; `--linked` counts links both ways. For example `search --text "release plan" --tags work --linked roadmap` ([decision 0092](../decisions.md#0092)) |
| `edit NAME`, then Ctrl+E (the viewer) | The note rendered, full screen, headings marked `◉ ○ ● ✿ ◆ ◇` by level. On a screen wider than the readable line length (105 columns, see `set`) the text is a centered column, headings and their text starting at its left edge; with `set readable_line_length off` it takes the full width and sections are indented under their headings. A line break in the note stays one. A note's frontmatter (a `---` line first in the note, up to the next `---` line) shows as its properties: keys dimmed and lined up, a `[a, b]` list's values comma-separated, a `- a` list's items one per row under the values, a line Crystal does not read dimmed as written; a value that is one `[[link]]` is a link you can click, and a `tags` property gives the note tags, as in Obsidian ([decision 0080](../decisions.md#0080)). Footnotes, `[^1]` and a `[^1]: …` line, show as numbers in superscript (`¹`), numbered in the order the note first refers to them, as on GitHub; a definition stays where you wrote it, its number hanging before its text. A footnote's number is a link: a click (or n and Enter) on a reference goes to its definition, on the definition's number back to the first reference, and Backspace returns. A `[^x]` with no definition stays as written, and a definition nothing refers to has a dimmed number. An inline footnote, Obsidian's `^[text]`, shows in place as `¹(text)`, its text dimmed, numbered together with the others in the order written. Obsidian's `==highlight==` shows without its `==`, on an olive background (light orange in light themes); a `==` with no partner on its line stays as written. Obsidian's comments, `%%text%%`, are hidden, inline or over several lines and blocks; a `%%` with no partner hides the rest of the note, and one inside code or a `[!secret]` body is text. As in Obsidian, links and tags in a comment still count (backlinks, `search --tags`, `mv`), but a heading or `^block` id in one is not offered as a link target. A callout, a quote whose first line is `> [!type] Title` (Obsidian's callouts, GitHub's `> [!NOTE]` alerts), shows as a box, as in Obsidian: no bar, its rows to the right edge on a dark shade of the type's color (a pale one in light themes), its title in bold in the type's color after the type's icon: blue for `note` ✎, `info` ℹ and `todo` ☑, cyan for `abstract` ▤, `tip` ✦ and their aliases, green for `success` ✓, yellow for `question` ?, orange for `warning` ⚠, red for `failure` ✗, `danger` ϟ and `bug` ✱, purple for `example` ≡, gray for `quote` ❝. A plain quote keeps its gray `│`. The type is read ignoring case, and an unknown type looks like `note`. Without a title it shows the type's name (an unknown type's as written). Nested quotes nest callouts. A callout written `> [!type]-` starts folded, its title ending in ` …`, and `> [!type]+` starts open; either folds and unfolds as a heading does, by a click on its title or Tab when it is at the top of the screen. One without `-` or `+` does not fold, as in Obsidian. A `> [!secret]` callout (purple, ⚿) shows its title, and its body as one fixed line, `•••••••• (click to show)`, the same whatever the body holds, so even its length does not show; a click on it (or n and Enter) shows the body until you leave the note, edit it or lock. It keeps a look over your shoulder, a shared screen or a screenshot off it, nothing more: the note holds it as any text, and its tags, headings and link targets still show in `search --tags`, `links` and the editor's `[[` suggestions ([decision 0081](../decisions.md#0081)). In Obsidian and on GitHub it is a plain callout. Tables are boxed; in a narrow window their cells wrap inside the box. Math, `$x_1$` inline and `$$…$$` on lines of its own, shows its TeX in the code style, without the `$`s; a `_` or `*` in it is no emphasis, and a `$$` alone on its line takes no row. About 200 common commands show as Unicode (Greek letters, operators, relations, arrows, sets, `\sum`, `\int`, `\infty`: `\alpha \to \beta` as `α → β`), and `^` or `_` before one character or a `{group}` as superscript or subscript where Unicode has each character (`x^2` as `x²`, `a_{ij}` as `aᵢⱼ`); anything else, such as `\frac{a}{b}`, stays as written. Code stands out on a gray background: inline code where it is (bold or struck through inside bold or struck-through text, as in Obsidian and live mode), a code block as a gray block as wide as its widest line, a longer line wrapping inside it. The viewer shows no line numbers and has no cursor: j/k and the arrows scroll a row, the mouse wheel three, Space and PgDn/PgUp a screen, g/G to the ends. Move the mouse over a heading and a bold orange marker shows left of it, `v` while its section is open, `>` once folded: click the heading or its marker to fold the section (` …`) or unfold it; Tab does the same for the section at the top of the screen. Folds are not saved. A click on a `[[link]]` follows it, to its note, `#Heading` or `#^block`. So does a Markdown link to a note, as Obsidian writes links with Wikilinks off: `[text](Folder/My%20note.md#Heading)`, percent-encoded, `.md` optional, `![text](note.md)` too, its address hidden. Its path is read from the note's own folder first (`./` and `../` as Obsidian's relative format writes them), then from the vault's top, and a bare name is a title, as in `[[plan]]` ([decision 0082](../decisions.md#0082)). A link to another kind of file (`pic.png`, a PDF) is no note link: Crystal holds notes only. Web and mail links (`[text](https://…)`, `<https://…>`, `mailto:`) are clickable: Ctrl+click in Ptyxis opens them, and their address is not shown. So is an address written bare, as on GitHub: `https://…`, `http://…` or `www.…` (opened as `https://`) at a line's start or after a blank or `(`, its trailing `.`, `,` or unmatched `)` left out; one holding a character beyond plain ASCII stays text; other links show their address and are not clickable. A link's text can name another site than the one it opens: in a note you did not write, read the target in the editor before clicking ([decision 0054](../decisions.md#0054)). n and N select the next and previous `[[link]]` and scroll to it, Enter follows it, Backspace goes back; b lists the notes linking here; y copies the first line shown and Y the whole note into Crystal's clipboard; q returns to the shell. The viewer takes the mouse, so select text to copy out with Shift+drag (see Copying). A bare title works when only one note has it ([decision 0052](../decisions.md#0052), [decision 0053](../decisions.md#0053), [decision 0057](../decisions.md#0057), [decision 0076](../decisions.md#0076)) |
| `edit NAME` | The note in the editor, a Markdown note in live mode (next row), a text note as written with line numbers: Ctrl+S saves, Ctrl+E saves and shows it rendered, the cursor's line where it was on the screen (and returns to the part of the note the viewer showed, the cursor left where it is; on a note a link led to, Ctrl+E edits that note instead, live; in the viewer q goes to the shell and Backspace back to the note a link came from, in the editor too), Ctrl+Q saves and closes. If a save fails (for example `vault.age` changed on disk), the editor stays and says so; Ctrl+Q right after closes without saving. Brackets close as you type: `(`, `[` and `{` bring their closer before a space, a closing bracket or the line's end (`[[` gives `[[]]`), and wrap selected text (select `Note`, type `[[`: `[[Note]]`); typing the closer steps over it, and Backspace in an empty pair deletes both. Inside `[[` a list of notes opens as you type, as in Obsidian: the words you type filter it, ↑/↓ choose, Enter, Tab or a click links the note (`]]` included), Esc closes it; only the best 100 matches are listed, so type more to find others. A note's `aliases` (its frontmatter property) are listed too, marked `↪` with the note's name dimmed after them; choosing one writes `[[Note|alias]]`, as Obsidian does, since an alias alone, `[[alias]]`, leads nowhere ([decision 0082](../decisions.md#0082)). After `[[name#` the list shows that note's headings, after `[[name#^` its paragraphs and list items (`[[#` and `[[#^`: those of the note you are editing), and the key line says which list is open. A paragraph without a `^id` gets a new one when you choose it, such as ` ^k3x9qa` at its end: in the note you are editing it is part of your edits (one Ctrl+Z takes it and the link back); in another note it is saved there at once, and the link is written only once that save worked ([decision 0075](../decisions.md#0075)). When no note has that name (`FOLDER/NAME` for one in a folder), Crystal asks "Create it?" in a panel below the output: Yes is selected first, ↑/↓ (or j/k, or a digit) choose, Enter confirms and Esc cancels. New notes are Markdown, so a name is typed without `.txt`; text notes made before still open as text. The note exists once Ctrl+S saves it. The mouse works in the editor: a click puts the cursor there, a drag selects, a double click selects a word and a triple click the line (in a live table, the word in the cell and the cell's text), the wheel scrolls the screen 3 rows and leaves the cursor where it is, even off screen (typing or an arrow key brings it back into view, a click puts it where you click); a click on a task's box in a list, `[ ]` or `[x]`, ticks or clears it, in live mode too, and the cursor stays (Ctrl+Z gives it back; the viewer leaves tasks as they are); typing replaces what is selected, and Ctrl+C copies it; a mouse selection is copied into Crystal's clipboard (as written) when you let go, the bottom right says how many characters ([decision 0073](../decisions.md#0073)). In the editor the terminal's own selection takes Shift (see Copying) |
| `edit NAME`, live mode | A Markdown note opens in the editor as above, with its Markdown shown as in Obsidian's live preview. Only what the cursor is in or right beside shows as written: a `**bold**` word, a link, inline code, a code block's fences while the cursor is in the block (its code stays green on gray, in a box that grows as you type), a list marker, a quote's `>` or a heading's `#`s when the cursor is on them (Home on a heading shows its `## `, to change its level); a heading keeps its icon and color while you type in it, and typing `## ` on a new line makes it a heading at once; type a space after `**bold**` and it is styled again. A selection shows everything it touches as written. Everything else hides its markup and looks as in the viewer, indented the same way: headings with their icon and color (their sections indented under them only with the readable column off), bold, italic, struck and `code` text styled without their marks, a link as its words, `•` for list markers with wrapped lines hanging under the text, a gray `│` for a quote's `>`, code blocks as a gray box, rules as a line across the text's width. Callouts show as in the viewer, a box on the type's tint with its icon and title, still tinted on the line the cursor is on, a `[!secret]` one's body as the one fixed line until the cursor or a selection is on its lines ([decision 0081](../decisions.md#0081)); the cursor on the first line shows its `[!type]`, and a `[!type]-` or `+` callout folds as a heading does, by its marker left of the title (`-` starts folded, and opens when the cursor goes in). Highlights show as in the viewer, and the cursor on one shows its `==`. Math shows as in the viewer, Unicode and all; the cursor in it shows its TeX as written, with its `$`s and a `$$` line. Comments show as written and dimmed, `%%` included, as in Obsidian's live preview (the viewer hides them); nothing in one is styled, a link, a fold or a boxed table, though a `[!secret]` in one stays hidden. Footnotes show as in the viewer, `¹` for `[^1]` and `¹(text)` for `^[text]`, a definition's number hanging before its text; the cursor on one shows it as written, and a click on a footnote's number puts the cursor at its definition's text, or back at the first reference. Frontmatter shows as the viewer's properties; a property's line shows as written while the cursor is on it, and the `---` lines while the cursor is in the frontmatter. Lines the viewer shows no row for are hidden too until the cursor reaches them: a code block's fence lines (they show while the cursor is in the block) and a Setext heading's underline. Blank lines show as written, as in Obsidian's live preview, so Enter on an empty line always adds a row, even where the viewer shows several blank lines as one. Where the viewer puts a blank row between two blocks your note writes on consecutive lines (a heading and its text, a paragraph and a list), live mode shows it too, so the rows look the same; a click on it goes to the line below. A table looks as in the viewer, boxed with its columns lined up; one wider than the screen has its columns narrowed and long cells wrapped inside them, as in the viewer. It stays boxed while you type in its cells, as in Obsidian: the arrows move through the cells' text (Left and Right go on to the next or previous cell at a cell's edge, Up and Down to the cell above or below, Home and End to the cell's start and end), and Tab and Shift+Tab go to the next and previous cell, row to row. As in Obsidian, Tab in the last cell of a row written short adds its missing cells, and Tab in the table's last cell adds a new row, the cursor in its first cell; typing into an empty cell gives `| x |`. On Tab, and when you move or click out of a table, its Markdown is padded so the pipes line up (one Ctrl+Z gives it back as written); a table Crystal could not pad without changing a cell's text, such as one with a tab in a cell or more cells in a row than in the header, stays as written. A cell's column widens while you edit its `**markup**`. A click or a drag in a table lands in the nearest cell, and a selection, even one reaching beyond the table, keeps it boxed with the selected cells highlighted. Backspace in a row whose cells are all empty deletes the row. Keys never break a table you cannot see the pipes of ([decision 0086](../decisions.md#0086)): Backspace and Delete stop at a cell's edges, a `|` you type or paste goes in as `\|` (GitHub's escaped pipe, shown as `|`), and Enter goes to the cell below, in the last row adding a row first. A paste of several lines into a cell, and typing, Delete or a cut over a selection that spans cells, are refused with a message; select whole rows (a triple click on each) to delete them, or the whole table to delete or replace it. A `|` inside a `[[link` in a cell is refused too: Obsidian writes an alias there as `[[note\|alias]]`, which Crystal does not read yet. A line typed right under a table, with no blank line between, is a row of it, as Markdown reads it: on the empty line under a table, press Enter first, so a blank line stays between them. A table too wide to give each column 3 characters, or with a tab or an invisible character in a cell, stays as written. Numbered lists stay as written. There are no line numbers, as in the viewer, and the title says `live`. The text is in the viewer's column (`set`), so Ctrl+E does not move it; a text note's editor uses the full width. Keys, undo, saving and Crystal's clipboard work as for a text note: Ctrl+C copies the Markdown as written. A click lands on the character drawn under it. What you are not editing works as in the viewer, by mouse: move the mouse over a heading and its bold orange marker shows left of it (`v` open, `>` folded); click the marker to fold the section (` …`) or unfold it; folding the section the cursor is in puts the cursor at the end of the heading's line. A fold opens by itself when the cursor or a selection goes into it (Up, Down, a paste, undo), and moves with your edits. A click on a `[[link]]`, or a Markdown link to a note, follows it: its note opens live at its heading or block (with unsaved changes Crystal asks you to Ctrl+S first); a web link opens with Ctrl+click, its address hidden; a bare `https://` or `www.` address is a web link too, as in the viewer. To edit a link, put the cursor in it with the arrows or click beside it. The viewer's keys (n/N, Enter, Backspace, Tab, y, Y) are typing keys here (Tab moves between a table's cells). A right click opens a menu of blocks to insert: Heading (H1 to H6), List (bulleted, numbered, task), Table, Callout (each type), Quote, Code block, Math block and Divider. Table shows a grid, as in Word: move the mouse over it to pick a size up to 6 columns by 6 rows below the header (shown as `3 × 2` under the grid) and click; with keys, → enters the grid and the arrows size it. Move the mouse over an entry with `▸` to show its submenu, each entry drawn as it will look; a description of the highlighted entry shows below. A click or Enter inserts the block on the clicked line if it is empty, else below it after a blank line, and puts the cursor where you type next; ↑/↓ or j/k move, → opens a submenu, ← goes back, Esc or a click elsewhere closes it, and one Ctrl+Z takes the block back. The menu does not open in a code block, a table, the frontmatter, a callout or `$$` math on lines of its own, and Shift+right-click still opens Ptyxis' own menu ([decision 0085](../decisions.md#0085)). A note over 1 MiB opens as written (the key line says so), as a text note always does ([decision 0045](../decisions.md#0045)) |
| `mv OLD NEW` | Renames or moves a note, keeping its type; `[[links]]` and Markdown links to it follow, each still leading where it did, and so do the moved note's own relative Markdown links (`../plan.md`); a Markdown link keeps its form (bare, from the vault's top or relative), `.md` and fragment, its new path percent-encoded as Obsidian writes it |
| `rm NAME` | Deletes a note for good, after you choose Yes in the panel below the output (No is selected first, so Enter alone keeps the note; Esc cancels) |
| `links` | Every `[[link]]` or Markdown link to a note that leads nowhere, and why; a Markdown one shown as `(path)`, decoded |
| `set` | Shows the settings. `set readable_line_length N` makes the viewer's and live mode's text at most N columns wide (105 to 305), centered, with no section indented in it; `off` uses the full width and indents sections under their headings. Settings are kept in memory only: every unlock, after a lock too, starts at 105. They will be kept inside the vault later ([decision 0078](../decisions.md#0078)) |
| `lock` | Wipes the notes, the shell's output and history and Crystal's clipboard from memory, and shows the lock screen (a cow and the passphrase prompt, at the top left). A wrong passphrase there asks again; Esc or Ctrl+C quits, while arrow keys and the mouse wheel are ignored ([decision 0074](../decisions.md#0074)). Crystal also locks by itself after 5 minutes without a key, in the shell, the search screen, the viewer and the editor; unsaved edits are saved first ([decision 0048](../decisions.md#0048)) |
| `help`, `clear`, `quit` | `quit` also as `exit`, or Ctrl+D on an empty line |

Put a name with spaces in quotes: `edit "meeting notes"`. Tab completes commands, `search`'s flags, tags after `--tags` and names after `--linked` (nothing after `--text`), note names and folders (a second Tab lists the
choices). On the prompt line, the arrow keys, Home and End move,
Ctrl+U, Ctrl+K and Ctrl+W delete, Up and Down recall earlier commands,
PgUp and PgDn scroll the output, Ctrl+C clears the line and Ctrl+L the
screen. Pasted text is always inserted as text, never run. The first
unlock of a vault on a device says so: rollback detection starts from that
point.

### Backups

Crystal has no backup code; use restic, borg or any file-level tool on
`~/.crystal` ([Backups](../design/backups.md)). Since deleting
is final, set this up together with Crystal. With restic and an external
drive:

```sh
restic init --repo /run/media/$USER/backup/crystal      # its own password, not Crystal's
restic --repo /run/media/$USER/backup/crystal backup ~/.crystal
restic --repo /run/media/$USER/backup/crystal forget --keep-daily 7 --keep-weekly 5 --keep-monthly 12 --prune
restic --repo /run/media/$USER/backup/crystal check
```

To restore, put the vault directory back with `restic restore` and open
it. If it is older than what this device last saw, Crystal says so and
asks you to type `restore`. Type it only if you restored the vault
yourself; otherwise someone may have put back an old copy. With no key
for 5 minutes at that question, Crystal quits and accepts nothing; the
next unlock asks again.

### Copying

`y` in the pager copies the line the `>` is on, as written, and `Y` the
whole note, into Crystal's own clipboard, which never leaves Crystal
([decision 0053](../decisions.md#0053)); in
the editor, Ctrl+C and Ctrl+X copy
the selection into it and Ctrl+V pastes from it. The terminal's own
Ctrl+Shift+C and Ctrl+Shift+V work with the system clipboard
([decision 0045](../decisions.md#0045)). Crystal
never writes to the system clipboard
([decision 0041](../decisions.md#0041)).

Text pasted with Ctrl+Shift+V is untrusted and arrives as plain text:
control characters and BiDi overrides are removed and broken bytes
replaced, and invisible characters are shown as `<U+XXXX>`. When anything
was removed or replaced, the editor and the shell say "Untrusted input sanitized and
pasted safely."; Ctrl+Z undoes the paste. Formatting (HTML) is never
kept; convert it to Markdown before copying if you need it
([decision 0047](../decisions.md#0047)).

To copy into another program, select the text with the mouse and use the
terminal's copy key (Ctrl+Shift+C in Ptyxis). In the editor and the
viewer, which take plain clicks and drags themselves, hold Shift while
selecting, and Shift+click to clear that selection again
([decision 0073](../decisions.md#0073), [decision 0076](../decisions.md#0076)).
That copies what is shown,
with hidden characters spelled out as `<U+XXXX>`, and the editor's line
numbers in front of each row too (in the viewer, a heading marker where the mouse is); hold Ctrl
while dragging (with Shift) for a block selection that leaves
them out, where the terminal has one. Unfold a section before selecting it: a fold's hidden lines are
not on screen, so they are not copied. What you copy this way
is on the system clipboard, where every program you run can read it and a
clipboard manager may keep it; Crystal cannot clear it.

## Memory locking (required)

**Why.** Crystal locks all of its memory with `mlockall` so decrypted notes
never reach swap or a hibernation image ([startup](../design/startup.md) step 4). Locked
memory counts against `RLIMIT_MEMLOCK`. Fedora's default is 8 MiB, which a
large vault could exhaust mid-session; a failed allocation then aborts
without zeroizing memory or saving edits. So Crystal requires at least
**2 GiB** (`harden::MEMLOCK_FLOOR`) and refuses to start below that:

```text
crystal: RLIMIT_MEMLOCK is 8192 KiB, need at least 2097152 KiB to keep notes out of swap; see docs/guide/setup.md
```

**Check the current limit** (in KiB; `unlimited` is fine too):

```sh
ulimit -l
```

**Raise it** (needs root once). Replace `user` with your login name
(`id -un`). The value is in KiB: 2097152 KiB = 2 GiB.

```sh
echo 'user - memlock 2097152' | run0 tee /etc/security/limits.d/90-crystal.conf
```

`-` sets both the soft and hard limit. On Fedora and secureblue, `pam_limits`
runs in the `system-auth` PAM stack, which `systemd-user` includes, so the
limit applies to your systemd user manager and every terminal it starts.

**Apply it:** reboot, or log out of every session so the systemd user manager
restarts. Opening a new terminal is not enough.

**Verify:**

```sh
ulimit -l                                              # expect 2097152
grep 'locked' /proc/$(pgrep -u "$(id -un)" -x systemd)/limits
```

The file itself may be readable by root only; that is fine, `pam_limits`
reads it as root.

**Trade-off.** Any process running as your user can now lock up to 2 GiB
of RAM. On a single-user desktop this is a minor denial-of-service risk; it
does not let anything read Crystal's memory.

**Undo:** `run0 rm /etc/security/limits.d/90-crystal.conf`, then reboot.

**Passphrase files.** The passphrase is stretched with scrypt, which needs
a lot of memory, and that memory is locked too. Crystal writes every
passphrase file at the same factor on every device, log N 20 (1 GiB,
about 2 s per unlock), which is half the 2 GiB floor, so any device that
starts Crystal opens any vault ([decision 0066](../decisions.md#0066)).
Vaults written at log N 18 before still open; `crystal passwd` moves
them to 20. A larger
limit, up to what your machine can spare (for example 16777216 KiB =
16 GiB), is fine and changes nothing else. A passphrase file that needs
more than your limit allows is refused with a message pointing here,
never a crash.

## ptrace and SELinux `deny_ptrace`

secureblue sets the SELinux boolean `deny_ptrace` to on. It blocks all
ptrace for normal users, including a parent tracing its own child. This is
stronger than Yama `ptrace_scope` and protects Crystal against same-user
malware ([threat model](../design/threat-model.md), A6). **Keep it on.**

Side effects for development:

- `strace` and `gdb -p` fail with `Permission denied` for every process, so
  "`gdb -p` fails" proves nothing on such a host. Crystal's own test
  (`harden::tests::lock_down_process_applies_every_setting`) reads the
  kernel's dumpable flag instead.
- The strace test (Phase 4: only ciphertext is written) cannot run here:
  Crystal is non-dumpable, so strace needs `CAP_SYS_PTRACE` to read what
  it writes and `CAP_DAC_READ_SEARCH` to name the files it writes to. It
  passed in CI on 2026-11-14; CI no longer starts the binary, since its
  kernel has no Landlock ABI 10 ([decision 0070](../decisions.md#0070)).

Check its state with `getsebool deny_ptrace`.

## Development tools

| Tool | Version | Install | Used for |
| --- | --- | --- | --- |
| Rust toolchain | pinned in `rust-toolchain.toml` | rustup installs it on first `cargo` run | build, clippy, rustfmt, musl target |
| cargo-deny | 0.20.2 | `cargo install --locked cargo-deny --version 0.20.2` | `cargo deny check` |
| cargo-audit | 0.22.2 | `cargo install --locked cargo-audit --version 0.22.2` | `cargo audit` |
| strace | any | `brew install strace` | syscall and disk-leak tests (see above) |

CI installs the same cargo-deny and cargo-audit versions
(`.github/workflows/ci.yml`); bump both places together.
