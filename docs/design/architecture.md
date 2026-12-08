# Architecture

One process, one crypto boundary: everything above the age layer handles plaintext in locked memory, everything below it handles only ciphertext.

```plain
                                        +----------------------+
                                        | Terminal emulator    |
                                        +----------------------+
                                                   ^
                                                   |  keys in, frames out
                                                   v
+-- Crystal process: mlocked, non-dumpable, Landlock + seccomp ------------+
| +----------------------------------------------------------------------+ |
| | Terminal guard + shell, search, editor, pager (own grid and backend) | |
| | alt screen, raw mode, cleared on exit, panic and signals             | |
| +----------------------------------------------------------------------+ |
|             |                                    ^                       |
|             v                                    v                       |
| +--------------------------------+    +--------------------------------+ |
| | Renderer + sanitizer           |    | Editor (own widget)            | |
| | pulldown-cmark events          |    | edits in locked memory         | |
| | control chars stripped         |    | never spawns $EDITOR           | |
| +--------------------------------+    +--------------------------------+ |
|             ^                                    ^                       |
|             |                                    v                       |
| +----------------------------------------------------------------------+ |
| | Note model + indexes built at unlock (names, links, tags)            | |
| | all notes, folders and titles, in zeroizing memory                   | |
| +----------------------------------------------------------------------+ |
|                                    ^                                     |
|                                    |  plaintext                          |
|                                    v                                     |
| +----------------------------------------------------------------------+ |
| | Crypto (the age crate)     <== CRYPTO BOUNDARY                       | |
| | identity boxed, wiped on drop; decrypts on unlock, encrypts on save  | |
| | unlocked by passphrase (scrypt), inside the sandbox                  | |
| +----------------------------------------------------------------------+ |
|                                    ^                                     |
|                                    |  ciphertext                         |
|                                    v                                     |
| +----------------------------------------------------------------------+ |
| | Vault I/O                                                            | |
| | single vault blob, Padme padding, atomic rename writes               | |
| +----------------------------------------------------------------------+ |
+--------------------------------------------------------------------------+
                                     ^
                                     |  ciphertext only
                                     v
                  +------------------------------------+
                  | ~/.crystal/NAME                    |
                  | vault.age and identity*.age only   |
                  +------------------------------------+
                                     |  copied, never decrypted
                                     v
                  +------------------------------------+
                  | Your backup tool (restic, borg)    |
                  | ciphertext copies                  |
                  +------------------------------------+
```

Unlock runs inside the sandbox: Landlock and seccomp are in force before the passphrase prompt ([decision 0059](../decisions.md#0059)), and Crystal starts no other process at any point (the age crate is built without its `plugin` feature, [decision 0093](../decisions.md#0093)), so exec is denied for the whole unlock and session.

The editor ([decision 0045](../decisions.md#0045)) is modeless, with common Ctrl keys. It edits one note in a zeroizing buffer that it grows by hand and an undo log, both wiped when it closes; only Ctrl+C and Ctrl+X copy into Crystal's clipboard. Ctrl+E saves and shows the editor's text in the pager, the cursor's line on the row it had, and back to what the pager showed, the cursor left where it is; Ctrl+Q saves and closes. After `[[` it suggests notes in a list under the cursor, filtered as you type and linked with Enter, Tab or a click; the list holds only note indexes and draws the session's names through the grid ([decision 0045](../decisions.md#0045)). After `[[name#` it lists that note's headings and after `#^` its paragraphs; choosing a paragraph without an id gives it a new `^id`, in another note saved at once through the usual save before the link is written ([decision 0075](../decisions.md#0075)). A click places the cursor, a drag selects, a double click selects a word and a triple click a line, and the wheel scrolls the screen, the cursor left where it is, even off screen, until a key or a click moves it; the mouse is captured while the editor or the pager shows, never in the shell or a prompt, so copying out of them takes Shift+drag; in the pager a click follows an internal link or folds a heading's section, and the mouse moving counts as no activity for auto-lock ([decision 0076](../decisions.md#0076)) ([decision 0073](../decisions.md#0073)). A save seals the whole vault to the recipient through the atomic writer; when `vault.age` changed on disk since Crystal read it, the save is refused and nothing is written (checked just before the write, not atomically with it). Unlock keeps only the vault's recipient for saving and wipes the identity; nothing is ever merged.

## Source layout

`src/` holds only `lib.rs` (the module list and `run`) and `main.rs` (which
calls `run`); every module sits in one of eight folders, one per layer of
the diagram above, in the order an audit reads them ([decision
0099](../decisions.md#0099), [Auditing Crystal](auditing.md)). Each
folder's `mod.rs` says what its layer trusts and what it keeps.

```text
src/
├── lib.rs, main.rs
├── startup/   the program's order: startup steps 2 to 11, the session in turns
│              cli (the command line), unlock, init, passwd, rm,
│              lock_screen, vault_commands, test_hooks (debug builds only)
├── os/        everything that talks to Linux
│              harden (rlimits, Landlock, seccomp), term (the tty, signals,
│              the prompt), alloc (installs the zeroizing allocator)
├── storage/   the crypto boundary and the disk
│              crypto (the only caller of age), vault (formats, atomic writer)
├── notes/     the unlocked vault in memory
│              model (NoteText), index, session (the one save), search, settings
├── md/        untrusted note text to text safe for the screen
│              safe (the sanitizer), render, and the Markdown extensions
├── ui/        drawing: grid, frame, screen, layout, wrap, widgets, clipboard
├── screens/   what the user sees: app (the session loop), shell, commands,
│              search_panel, editor, pager
└── checks/    hostile_input (tests only), fuzz (fuzz builds only)
```

The list is the reading order, not the order of use. `startup` and
`screens` use the layers below them; `notes` uses `storage`, `md` and
`ui`; `md` draws with `ui`'s grid types; `notes::model` (`NoteText`) is
the type every layer shares, `storage` included; `os::term`'s prompt
returns a `storage::crypto` passphrase. A few imports run the other way:
`ui::grid` checks links with `md::link`, `md::blocks` reads
`notes::index`, and `notes::model` takes `ui::grid::is_forbidden` for
names and `storage::crypto::fill_random` for ids. They are named here so
a reader expects them; removing them would move types and is not planned.

The editor's code (`src/screens/editor/`) is split so each file does one job and can be audited alone (steps RF1 to RF8); each file's header says its job and the invariants it keeps:

| Module | Its one job | What it keeps |
| --- | --- | --- |
| `editor.rs` | The editor's state; keys to actions | Terminal-free: keys in, an action out |
| `editor/mouse.rs`, `block_menu.rs`, `edits.rs` | The mouse; the block menu's keys and clicks; every change to the text | Changes go through the buffer; none breaks a live table ([0086](../decisions.md#0086)) |
| `editor/buffer.rs` | The text and its undo log | Grown by hand, so no copy of note text is left unwiped |
| `editor/motion.rs` | Where the cursor and the selection go | Always on a grapheme boundary |
| `editor/brackets.rs` | `()`, `[]`, `{}` closing as you type | Both brackets go in or neither |
| `editor/cells.rs` | A table's cells around the cursor in live mode, for the keys | Pure, from the editor's kept parse, the one the view draws from (made again only after the text changes); the cursor only in cells' text |
| `editor/suggest.rs` | The link list under `[[`, its keys and mouse | Note indexes and ranges, no copies of names |
| `editor/suggest/query.rs` | The typed link and what it matches | Pure; at most `MAX_MATCHES` entries |
| `editor/suggest/ids.rs` | New `^id`s and the request to save one into another note | Unbiased random ids; a refusal changes nothing |
| `editor/live.rs`, `live/layout.rs` | Live mode's parse: runs, elements, each line's prefix | Ranges of the text only |
| `live/runs.rs`, `pieces.rs`, `measure.rs`, `layout/containers.rs`, `layout/rows.rs` | The run list; text, comments, footnotes and properties; widths; containers; each line's prefix | Ranges of the text only |
| `editor/view.rs` | `View`: state between frames | No map of cells: the mouse walks the rows again |
| `editor/view/draw.rs`, `mouse.rs`, `scroll.rs` | Drawing a frame; the mouse; scrolling | Every grapheme through `glyph` |
| `editor/view/glyph.rs` | One grapheme: its width and how it is drawn | Decision 0037: nothing hidden reaches the terminal |
| `editor/view/rows.rs` | The row walk, for drawing, scrolling, clicks | One walk for all, so they never disagree |
| `editor/view/look.rs`, `look/steps.rs` | Live mode's look of one frame, and the steps that build it | Whatever the cursor or the selection touches is drawn as written |
| `editor/view/fold.rs` | Folded sections | Kept as offsets, moved by every edit; the cursor never in a fold |
| `editor/view/table.rs` | Boxed tables | A boxed line holds no cursor position |
| `editor/view/suggestions.rs` | Drawing the link list | Names through the grid's checks |

Outside the editor, the files that were split the same way (step AR3, AR10; paths under `src/`):

| Module | Its one job | What it keeps |
| --- | --- | --- |
| `os/term.rs` | The terminal guard: raw mode and the alternate screen, restored on drop, panic and suspend | Note text never reaches the main screen |
| `os/term/signals.rs` | Signals as bytes on self-pipes | Every signal that would kill Crystal ends it through the normal exit path |
| `os/term/wait.rs` | The main loop's wait, the idle clocks, the window size | Sleep counts toward auto-lock ([0050](../decisions.md#0050)) |
| `os/term/prompt.rs` | Passphrase and public-line prompts | Fixed, zeroizing buffers; escape sequences skipped or cancel |
| `notes/index.rs` | The index's types, built at unlock | Zeroizing names, tags and links |
| `notes/index/scan.rs`, `lookup.rs`, `links.rs`, `relink.rs` | Reading a note for the index; finding notes by name; following links; rewriting links on a rename | Links only where the parser reads them, never inside code |
| `md/render.rs` | The renderer's types and entry points | Everything drawn is `SafeText` or fixed text |
| `md/render/builder.rs`, `inline.rs`, `blocks.rs`, `table.rs`, `layout.rs`, `page.rs` | The event loop; inline pieces; block starts and ends; boxed tables; line layout; the finished page | No recursion: containers are a stack |
| `screens/pager.rs`, `pager/draw.rs`, `scroll.rs`, `links.rs` | The viewer's state and keys; drawing; scrolling and folds; links and the mouse | Never opens a web link itself ([0076](../decisions.md#0076)) |
| `screens/app.rs`, `app/editing.rs`, `app/names.rs` | The session loop; opening, saving and following for the editor; names for completion | A save failure never loses the editor's text |
| `checks/hostile_input.rs` | Property tests at every trust boundary (tests only) | See [Auditing Crystal](auditing.md) |

A test block longer than about 300 lines lives in a `tests.rs` beside its
module (`screens/editor/view/tests.rs` for `screens/editor/view.rs`), so each file of code
stays short; its proptest seeds move with it (`proptest-regressions/`).

The vault identity is held in a `Box` and wiped on drop by its own key type, not in a `secrecy::SecretBox` as first planned; see [decision 0013](../decisions.md#0013).
