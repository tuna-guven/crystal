# Storage: layout, formats and keys

## On-disk layout

Vaults live in one fixed place, `~/.local/share/crystal/NAME`, and are opened by name ([decision 0078](../decisions.md#0078)). There is no option to put a vault elsewhere; to sync or back up a vault, point Syncthing or restic at its directory.

```text
~/.local/share/crystal/        mode 0700; created by the first crystal init
  NAME/                        one vault, mode 0700
    VERSION                    plaintext: the newest blob format in this directory
    identity.age               vault X25519 identity, encrypted to the vault's passphrase
    vault.age                  the entire vault: every note, padded and encrypted
~/.local/state/crystal/        mode 0700; local only, never synced or backed up
  NAME.pin                     the vault's vault_id, pinned at init or first unlock
  <vault_id>.gen               last seen vault generation
```

## Vault directory

- *Finding a vault:* `HOME` is the only input (startup step 3). `~/.local/share/crystal` is reached from `HOME` one component at a time with `O_NOFOLLOW`, so a symlink anywhere is refused; `.local` and `share` must be yours and not group- or world-writable; `crystal` and the vault directory must be yours and mode 0700. The vault directory must hold a valid [`VERSION`](#version). NAME follows the vault name rules (startup step 6), so it can never be a path.
- *Listing:* `crystal` with no argument, and completion, list the directories in `~/.local/share/crystal`.
- *Pin* (`NAME.pin`): 64 lowercase hex digits of the `vault_id` and a newline, a fixed public format written by the atomic writer ([decision 0012](../decisions.md#0012)). `crystal init` writes it; on a device without it (a vault synced or restored here), the first unlock writes it and says so. Unlock refuses a vault whose `vault_id` differs from the pin, so one of your vaults cannot be swapped in for another under its name.
- *One passphrase per vault:* the one that seals its `identity.age`. Unlock runs scrypt once.
- *`crystal passwd NAME`* ([decision 0065](../decisions.md#0065)): asks for the current passphrase and checks it, shows the generated new one ([decision 0083](../decisions.md#0083); a failure after that says it was not set), unlocks as `crystal unlock` does (pin, counter, `restore` question), then moves the vault to a new identity under the new passphrase in three writes: `vault.age` sealed to the old and the new recipient, `identity.age`, then `vault.age` to the new recipient alone. After a crash at any point the vault opens with the old or the new passphrase; a failure says which. Copies of the old `identity.age` open nothing saved afterwards; copies of the old `vault.age` still open with the old passphrase.
- *No recovery code* ([decision 0064](../decisions.md#0064)): a forgotten passphrase loses the vault. An older vault may still hold `identity.backup.age`, sealed to a recovery code Crystal used to make; unlock ignores it, and it should be deleted by hand, since it still opens the vault with that code.
- *`crystal rm NAME`:* asks for the name again, says that only a backup can bring the vault back, then removes `VERSION`, `identity.age`, `vault.age`, an older vault's `identity.backup.age`, `vault.sync-conflict-*.age`, leftover atomic-writer temp files, the directory, and the vault's `.pin` and `.gen`. Any other file stays, and so does the directory, and the message says so. There is no trash ([decision 0078](../decisions.md#0078)).
- *SELinux:* the policy labels `~/.local/share/crystal` statically; every vault is covered ([Sandboxing](sandboxing.md)).
- *Settings:* they will live inside `vault.age`, encrypted and authenticated with the notes ([decision 0078](../decisions.md#0078)); there is no config file. Until then a setting is kept in memory only and every unlock starts from its default. The auto-lock time is fixed at 5 minutes and colors follow the terminal's theme ([0048](../decisions.md#0048)). No setting may loosen security.

## Key design

`crystal init` generates a random vault X25519 identity. `identity.age` holds it, encrypted to the vault's scrypt passphrase ([decision 0004](../decisions.md#0004)); `vault.age` is encrypted to the vault recipient, the identity's public half. Saving needs only the recipient, never the passphrase. A new passphrase comes with a new identity (`crystal passwd`, [decision 0065](../decisions.md#0065)), so the vault is sealed again to the new recipient. There is no second copy and no recovery code ([decision 0064](../decisions.md#0064)).

**`crystal init NAME`** (`init.rs`, [decision 0022](../decisions.md#0022), [decision 0078](../decisions.md#0078)) creates nothing until everything is known:

1. `~/.local/share/crystal` is opened, or created (0700) if missing, with the checks under [Vault directory](#vault-directory); `NAME` must not exist in it, not even as a symlink.
2. A new passphrase is generated and shown until Enter: 20 Crockford base32 symbols, 100 bits, `XXXX-XXXX-XXXX-XXXX-XXXX` ([decision 0083](../decisions.md#0083)). Esc, or 5 minutes without Enter, stops here.
3. Created, in order: the vault directory (0700), `VERSION`, a new identity and random `vault_id`, `identity.age`, and an empty `vault.age` at generation 1 (each 0600, through the atomic writer). The finished directory must pass the full vault check; then `NAME.pin` and the rollback counter are written.

If a step in 3 fails, the files, the vault directory and the pin are removed again, and the error says so. `~/.local/share/crystal` itself is created before the prompts, like the state directory, and stays; a directory that existed before is never removed.

## Vault contents

The decrypted vault is a small database of note records: postcard, then Padmé-padded and encrypted. Folders are metadata, and links and tags are read from the text ([decision 0034](../decisions.md#0034)).

**Format 2** (`vault::codec`, written since step L2; name rules in `model::name`). Postcard writes integers as varints, and strings and lists with a varint length first:

```text
format: u16 = 2 | vault_id: [u8; 32] | generation: u64 | notes: [Note]
Note = id: [u8; 16] | folder: str | title: str | created: u64 | modified: u64 | body: str
```

- *Names:* a note's name is `folder/title`, or `title` when `folder` is empty. `folder` is segments joined by `/`, at most 32 levels and 1 KiB. A title or folder segment is 1 to 255 bytes, has no leading or trailing space, is not `.` or `..`, and contains none of `[ ] # ^ | \ / : * ? " < >`, no control or BiDi character and no invisible one such as a zero-width space ([decision 0040](../decisions.md#0040)). Names are unique per vault, compared case-insensitively. These are Obsidian's rules, and valid file names for an export.
- *Links:* Obsidian syntax in the body (followed in the viewer, Ctrl+E in `edit`; broken ones listed by `links`): `[[name]]`, `[[name|shown text]]`, `[[name#Heading]]`, `[[name#^block-id]]`, `[[#Heading]]`. A target without `/` matches a unique title. A block id `^id` ends a paragraph or list item. An embed, `![[name]]`, is a link like any other (backlinks, `links`, and `mv` rewrites it), shown as a plain link, as in Obsidian minus the inlined content. `mv` rewrites links to the renamed note in the same save; a broken link is reported, never silently changed.
- *Tags:* `#tag` in the body outside code (letters, digits, `_`, `-`, `/`, not only digits), and the values of a `tags` (or `tag`) property in the frontmatter, as in Obsidian.
- *Properties:* frontmatter, `---` lines first in the note, read as `key: value`, `key: [a, b]` and `- a` lists; a value that is one `[[link]]` is a link like any other ([decision 0080](../decisions.md#0080)).
- *Plain text:* a note whose title ends in `.txt` (hidden in the shell, which shows the type instead) is shown as written, with no Markdown, links or tags read from it ([decision 0038](../decisions.md#0038)); every other note is Markdown. `edit` creates only Markdown notes; text notes made before keep their type.
- *Indexes:* name, title, tag, links, backlinks, headings and block ids are built in zeroizing memory at unlock and after every save, never stored.
- *Format 1* ([decision 0034](../decisions.md#0034)), written by Crystal before step L2, has no `folder` and a separate `tags: [str]` field after `title`. It is still read: the folder is empty and its tags are appended to the body as `#tag`, after an empty line. Its notes must meet format 2's name rules (non-empty titles without `/` and the other reserved characters, unique ignoring case); otherwise the vault is refused, never renamed silently. The next save writes format 2.

`created` and `modified` are seconds since the Unix epoch. The format number is decoded on its own first, so an unknown format is refused before anything else is parsed. A golden-bytes test pins each format's exact encoding.

**Limits**, enforced when decoding and when encoding, so Crystal never writes a vault it would refuse to read:

| Limit | Value |
| --- | --- |
| Notes per vault | 100 000 |
| Title, folder segment | 255 bytes |
| Folder | 32 levels, 1 KiB |
| Body | 8 MiB |
| Whole vault, padded | 32 MiB (`crypto::MAX_PLAINTEXT`) |

Note ids and names must be unique, and no bytes may follow the last note. Limits are checked before any note text is copied out of the decrypted buffer.

**Pipeline.** `vault::format::seal` is encode, then Padmé pad, then encrypt to the vault recipient; `open` is the reverse. Every plaintext stage lives in a zeroizing buffer of exact size. age authenticates the whole file, so a changed byte anywhere fails at decryption, before padding or contents are looked at.

**Size on disk.** The encrypted payload is exactly the Padmé frame plus age's nonce and 16-byte tag per 64 KiB chunk. The header around it holds the recipient stanza and a "grease" stanza that age adds with a random size of up to about 200 bytes, so the file size is the Padmé bucket plus a small random amount, unrelated to the notes.

## VERSION

The vault directory's `VERSION` file holds the newest blob format the directory may contain; unlock accepts a `vault.age` whose format is at most that number ([decision 0034](../decisions.md#0034)). A save that first writes a newer format writes `VERSION` before `vault.age`, so a crash in between leaves a readable vault (`session::Session::save`; `crystal init` writes `2`). A `vault.age` in a newer format than `VERSION` allows is refused after decryption. The file holds the format number in ASCII decimal and one newline (`2\n`): no sign, no leading zero, no `\r`, spaces or second line. It is plaintext by design ([decision 0012](../decisions.md#0012)) and is read first at unlock, so an unknown format is refused before anything is decrypted. `vault::format::read_version` opens it with `O_NOFOLLOW` and `O_NONBLOCK` (a FIFO cannot block the open), refuses anything but a regular file, and reads at most seven bytes whatever the file's size. A directory without `VERSION` is not a vault. `crystal init` writes it through the atomic writer.

## Integrity

One age stream authenticates every note at once, so swapping, injecting or deleting single notes is impossible by construction. The embedded `vault_id`, checked against `NAME.pin`, rejects a vault from elsewhere, and the local generation file catches an older copy (rollback).

age protects integrity under the vault's key; it does not authenticate who wrote the file. Anyone who knows the vault's recipient (its `age1…` public key) could write a valid `vault.age`. Crystal therefore keeps the recipient private: it exists only in memory, derived from the identity, and is never written, shown, logged or passed on ([decision 0044](../decisions.md#0044)).

## Rollback

age proves a file was not changed since it was sealed to the vault's key (and, while the recipient stays private, that Crystal sealed it; [decision 0044](../decisions.md#0044)), not that it is the newest. Someone who controls the storage or sync (A1) could put back an older `vault.age`, undoing edits. Each file therefore carries a `generation` (+1 per write), and the state directory keeps the last one this device has seen ([decision 0019](../decisions.md#0019)):

| File | Counter |
| --- | --- |
| `vault.age` | `~/.local/state/crystal/<vault_id as 64 lowercase hex>.gen` |

- **Format:** the generation in ASCII decimal and one newline (`42\n`), with exactly one valid spelling, the same rules as `VERSION`. Written through the atomic writer (`PublicBytes::generation`), mode 0600.
- **On open** (`vault::generation::accept_on_open`), after a successful decrypt: equal or higher is accepted and the counter set to it. No counter means the first unlock on this device; rollback detection starts from there, and the user is told.
- **Older vault: restore or attack** ([decision 0036](../decisions.md#0036); `generation::open_or_older`, `restore`): a generation lower than the counter stops the unlock with both numbers and an explanation: the vault was restored from a backup, or someone put back an old copy. Typing `restore` accepts it and sets the counter to the vault's generation; anything else exits and changes nothing. The text says not to type `restore` unless you restored the vault yourself. This is the only way a counter is lowered.
- **On save** (`record_save`): the counter is written after the rename of the new file has committed. A crash in between leaves the counter one behind the file, which the next open accepts and catches up. A saved generation below the counter (another writer got ahead) is reported, and the counter is not lowered.
- **Fail closed:** a counter that is not exactly a decimal number and a newline, or is not a regular file, is refused. Crystal never resets a counter it cannot read; the user must look at it.
- **Limits:** detection is relative to what *this device* has seen. A fresh device, or one whose state directory was lost, accepts whatever it sees first. The counters are plaintext, so a process running as you can lower or delete them (A5); this is accepted, see the decision record.

## Save sequence

Serialize, pad, encrypt to a temp file, `fsync`, rename over `vault.age`, `fsync` the directory. The rename is the commit point; a crash leaves either the old vault or the new one, never a mix. Then the vault's generation counter is updated ([Rollback](#rollback)).

*As built (`session::Session::save`, step E5; [decision 0045](../decisions.md#0045)):* unlock keeps the vault's recipient (in a type with no `Debug` or `Display`, [decision 0044](../decisions.md#0044)) and the stamp of the `vault.age` it decrypted, and wipes the identity. A save seals the vault with generation + 1 and the new `modified` time, then compares `vault.age`'s stamp with that one and refuses, writing nothing, if the file was replaced; it never merges. Only then does it write `VERSION` when the directory still says format 1, and `vault.age`. The check is the last step before the first write, but it cannot be atomic with the rename: a file that lands between the two is overwritten. The stamp never vouches for a file Crystal did not read or write: unlock takes it from the opened file before reading it, and a save from the descriptor it wrote the new file through, after the rename, rather than looking the name up again (security review SR2). A failure before the rename undoes the change in memory as well, so memory always matches the file; a failed directory `fsync` or counter update comes after the commit and is reported as saved, with a warning. After a failed directory `fsync` the counter is left behind on purpose: if a power loss undid the rename, a counter ahead of the file would stop the next unlock as a possible rollback; one behind is caught up by the next open.

## Costs of one blob, accepted

Every save re-encrypts the whole vault (milliseconds for a few MB of text); all notes sit decrypted in locked memory while unlocked, so auto-lock matters more; a Syncthing conflict produces a second `vault.sync-conflict-*.age`, which Crystal refuses at unlock: keep one version and move the other out of the vault directory. A `vault.age` that changed on disk during a session is not overwritten: the save is refused, and the edits stay in the editor until it closes, then they are lost (except in the moment between the check and the rename, see above). Nothing is merged ([decision 0045](../decisions.md#0045)).

## Open questions

- Stronger scrypt: settled ([decision 0066](../decisions.md#0066)). Every passphrase file is written at one fixed factor, log N 20 (1 GiB, about 2 s per unlock), with a 2 GiB locked-memory floor; a per-vault setting such as `--scrypt-memory` was rejected. Older files at log N 18 still open, and `crystal passwd` rewrites them.
- Post-quantum: a hybrid ML-KEM recipient type for the vault recipient, since synced ciphertext is exposed to harvest-now, decrypt-later. Go age 1.3+ has native ML-KEM-768 + X25519 recipients. Avoid unaudited third-party PQ crates, and avoid PQ via a plugin, since notes are encrypted on every save and plugins need execve. (Asked first as "does the pinned `age` crate support one?"; the crate is gone since C3, see the update below.)
  - *Answer (2026-11-06, #4):* not yet; the vault recipient stays X25519. The pinned `age` 0.11.5 has only X25519, scrypt and plugin recipients. The newer 0.12 line adds `tagpq` (`mlkem768p256tag`), but it is encryption-only: decrypting needs a hardware tag through a plugin, so it cannot be the vault's own recipient. 0.12 also pulls in `p256` and `crypto-bigint` 0.5, which has a timing advisory (RUSTSEC-2026-0387), for that feature alone. Neither line has a native hybrid ML-KEM-768 + X25519 identity like Go age 1.3's. Revisit when rage ships one: upgrade `age` and re-encrypt the vault to the new recipient on the next save. See [decision 0003](../decisions.md#0003).
  - *Update (2026-11-09, C1):* Crystal now has its own implementation of the age v1 format ([decision 0042](../decisions.md#0042)), so the path no longer runs through rage or a crate upgrade: the hybrid recipient (specified by C2SP and in the CCTV vectors as `hybrid_*`) can be ported into `src/age_v1/` once an ML-KEM implementation is approved, and the vault re-encrypted on the next save. Until then the vault recipient stays X25519.
  - *Note (2026-11-09):* planned as its own step after Phase 4, before real notes go into a vault. Its decision record weighs the ML-KEM-768 implementations (`libcrux-ml-kem`, formally verified, against RustCrypto's `ml-kem`, and what each brings for SHA-3/SHAKE), checking their review status at that time; whether rage ships the hybrid recipient by then, so it can be ported as 0042 requires, or else from Go age and the specification as an exception; and the CCTV `hybrid_*` vectors, which then run. Only the X25519 key wrap is exposed to a quantum attacker; ChaCha20-Poly1305 and the 128-bit file key are not at risk in practice. No dependency is added before it is approved.
- Per-note files versus one encrypted vault blob: decided, one vault blob ([decision 0001](../decisions.md#0001), confirmed by [decision 0034](../decisions.md#0034)). It hides note count, sizes and which note changed, at the cost of whole-vault conflicts and all notes in memory while unlocked. A separate metadata file was rejected for the same reason as a stored link table: a second source of truth.
