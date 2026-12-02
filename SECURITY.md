# Security policy

Crystal is an encrypted Markdown vault for the terminal. Security review
by others is welcome, and reports are taken seriously.

## Reporting a vulnerability

Please report privately, through GitHub's private vulnerability
reporting: on the repository's **Security** tab, choose **Report a
vulnerability**. Do not open a public issue for anything that could put
someone's notes at risk.

A useful report says:

- what an attacker can do, and which attacker of the
  [threat model](docs/design/threat-model.md) (A1 to A9) it is;
- the Crystal version or commit, and the kernel version (Crystal
  requires Landlock ABI 10);
- how to reproduce it, with a vault made for the purpose: never send a
  real vault, passphrase or note.

## What counts

In scope: anything that lets an attacker the threat model lists as "In"
read or change notes, learn a passphrase or key, make Crystal write
plaintext, make note text or pasted text act on the terminal, escape the
sandbox, or crash Crystal with a file or note. Also anything that makes a
release binary differ from what its tagged source builds.

Out of scope, as the threat model says: root, kernel exploits, cold boot
and other attacks on the machine itself (A7), and someone watching the
screen (A8).

## Supported versions

Crystal has no stable release yet; fixes go to `main` and into the next
release.

## Verifying a release

Every release binary is built reproducibly and its `SHA256SUMS` is signed
with an SSH key held on a hardware key. See
[Installation](docs/guide/installation.md) for the two commands that
check both, and [Auditing Crystal](docs/design/auditing.md) for where to
start a code review.
