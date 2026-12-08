#!/bin/sh
# Round trips with Go age, the reference age implementation
# (docs/development/testing.md, "age v1 conformance"): what Crystal writes
# through the age crate (src/storage/crypto.rs, decision 0093), post-quantum and
# scrypt files, must open with Go age, and Go age's files with Crystal. Runs
# the ignored tests in src/storage/crypto/go_age.rs. Run it by hand on every update
# of the age crate, whenever src/storage/crypto.rs changes, and before a release;
# CI has no Go age.
#
# Needs Go age 1.3 or later on PATH (post-quantum keys, `age-keygen -pq`):
# `age`, `age-keygen`, and
# `age-plugin-batchpass` (shipped with age 1.3), which reads the test
# passphrase from AGE_PASSPHRASE, since `age` itself reads passphrases only
# from a terminal. About 10 seconds.
set -eu

for tool in age age-keygen age-plugin-batchpass; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "check-go-age: $tool not found on PATH (needs Go age 1.3 or later)" >&2
        exit 1
    fi
done

# `age --version` prints "v1.3.2"; a development build prints "(devel)",
# which is refused: the version must be known.
version=$(age --version)
major_minor=$(printf '%s\n' "$version" | sed -n 's/^v\([0-9][0-9]*\)\.\([0-9][0-9]*\)\..*/\1 \2/p')
if [ -z "$major_minor" ]; then
    echo "check-go-age: cannot read the version of age: $version" >&2
    exit 1
fi
set -- $major_minor
if [ "$1" -lt 1 ] || { [ "$1" -eq 1 ] && [ "$2" -lt 3 ]; }; then
    echo "check-go-age: age $version is too old (needs 1.3 or later)" >&2
    exit 1
fi

echo "== Go age $version: $(command -v age)"
cargo test --locked --lib crypto::go_age -- --ignored
