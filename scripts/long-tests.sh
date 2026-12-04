#!/bin/sh
# Long property-test runs (docs/development/testing.md, "Property tests"):
# the same tests `cargo test` runs with proptest's default 256 cases, here
# with far more, in a release build. Run before a release, and weekly in CI
# (.github/workflows/long-tests.yml). Takes about 40 minutes on a desktop,
# about 60 in CI (timeout 90).
#
# Needs RLIMIT_MEMLOCK at Crystal's floor (2 GiB), like `cargo test`. The unit
# tests live in the library since step S11a, hence --lib (with --bin
# crystal, which has no tests, a run would pass having run nothing).
set -eu

# Untrusted text: the renderer, sanitizer, the blocks a link can point
# into, wrapping, names, key decoding, the vault codec, the editor (buffer,
# keys, the mouse and link suggestions) and the prompts
# (escape sequences skipped, decision 0074). About 1 to 2.5 minutes each
# per million cases (md::blocks about 6, the editor about 21, with link
# suggestions).
for module in md::render md::safe md::blocks ui::wrap model::name vault::codec editor term; do
    echo "== $module: 1000000 cases"
    PROPTEST_CASES=1000000 cargo test --locked --release --lib "$module"
done

# Every case of clean_pastes_report_nothing starts a paste, which allocates
# and zeroizes the full 8 MiB paste buffer (about 5 ms a case, 80 minutes
# per million): fewer cases for it, a million for the rest of shell::keys.
echo "== shell::keys: 1000000 cases"
PROPTEST_CASES=1000000 cargo test --locked --release --lib shell::keys -- --skip clean_pastes_report_nothing
echo "== shell::keys::tests::clean_pastes_report_nothing: 10000 cases"
PROPTEST_CASES=10000 cargo test --locked --release --lib shell::keys::tests::clean_pastes_report_nothing -- --exact

# The age crate through Crystal's crypto boundary (decision 0093): hostile
# file bytes, refused without a panic. age times scrypt each time a
# passphrase identity is made (about 1.5 ms a case): 200000 cases, about 5
# minutes. Round trips and damaged valid files are age's own tests and the
# fuzz target's.
echo "== crypto::tests::hostile_bytes_are_refused: 200000 cases"
PROPTEST_CASES=200000 cargo test --locked --release --lib crypto::tests::hostile_bytes_are_refused -- --exact

# Padme padding allocates up to megabytes per case: fewer cases.
echo "== vault::padme: 10000 cases"
PROPTEST_CASES=10000 cargo test --locked --release --lib vault::padme
