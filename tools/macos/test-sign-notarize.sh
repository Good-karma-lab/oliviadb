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
# A real signature, with a self-signed test certificate, when rcodesign and a Mach-O file are at hand
# (the notary step needs Apple's service and is not run: OLIVIADB_SIGN_TEST_ONLY).
if command -v rcodesign >/dev/null 2>&1 && [ -n "${OLIVIADB_TEST_MACHO:-}" ]; then
  mkdir "$T/d"; cp "$OLIVIADB_TEST_MACHO" "$T/d/prog"
  rcodesign generate-self-signed-certificate --person-name "OliviaDB test" --p12-file "$T/t.p12" --p12-password pw >/dev/null 2>&1 || fail "no test certificate"
  MACOS_CERT_P12=$(base64 < "$T/t.p12" | tr -d '\n') MACOS_CERT_PASSWORD=pw OLIVIADB_SIGN_TEST_ONLY=1 sh ./sign-notarize.sh "$T/d" >"$T/d.out" 2>&1 || fail "signing with a test certificate failed: $(cat "$T/d.out")"
  rcodesign print-signature-info "$T/d/prog" | grep -qi runtime || fail "the signature has no hardened runtime flag"
fi
echo "test-sign-notarize: ok"
