#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# tools/macos/sign-notarize.sh must not go on without a certificate unless an unsigned build is
# asked for explicitly (it is what keeps a release from publishing unsigned binaries with exit 0).
# Runs everywhere: the checks stop before any macOS tool is used.
set -u
cd "$(dirname "$0")"
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
fail() { echo "test-sign-notarize: $*" >&2; exit 1; }
mkdir "$T/a" "$T/b" "$T/c"
env -i PATH="$PATH" sh ./sign-notarize.sh "$T/a" >"$T/a.out" 2>&1 && fail "no certificate must fail (exit 0)"
grep -q "refusing to go on" "$T/a.out" || fail "the refusal does not say why: $(cat "$T/a.out")"
[ ! -e "$T/a/UNSIGNED.txt" ] || fail "a refused run wrote UNSIGNED.txt"
env -i PATH="$PATH" MACOS_CERT_P12= sh ./sign-notarize.sh "$T/a" >/dev/null 2>&1 && fail "an empty certificate must fail"
env -i PATH="$PATH" OLIVIADB_UNSIGNED_OK=0 sh ./sign-notarize.sh "$T/a" >/dev/null 2>&1 && fail "OLIVIADB_UNSIGNED_OK=0 must fail"
env -i PATH="$PATH" OLIVIADB_UNSIGNED_OK=1 sh ./sign-notarize.sh "$T/b" >"$T/b.out" 2>&1 || fail "an explicit unsigned build must succeed: $(cat "$T/b.out")"
grep -q "UNSIGNED BUILD" "$T/b.out" || fail "an unsigned build does not say so"
[ -s "$T/b/UNSIGNED.txt" ] || fail "an unsigned build leaves no UNSIGNED.txt"
# with a certificate but without the rest of the secrets it still fails
env -i PATH="$PATH" MACOS_CERT_P12=x OLIVIADB_UNSIGNED_OK=1 sh ./sign-notarize.sh "$T/c" >/dev/null 2>&1 && fail "a certificate without its secrets must fail even with OLIVIADB_UNSIGNED_OK=1"
echo "test-sign-notarize: ok"
