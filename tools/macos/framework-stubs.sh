#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# Writes link stubs (text-based stub libraries, .tbd) for the two Apple frameworks the macOS
# binaries link, Security and CoreFoundation, and for libiconv, into DIR (OliviaDB/oliviadb#372). They are needed
# only for linking on Linux, where there is no macOS SDK: rustls-native-certs reads the system
# trust store through security-framework, whose -sys crates declare the functions and constants
# they call. The stubs name those symbols (the names the two crates declare, taken from their
# sources in this build's Cargo.lock: security-framework-sys links Security and
# core-foundation-sys links CoreFoundation, nothing else) and the frameworks' public install names. No SDK file is read or copied, and
# nothing of the stubs ships: the program binds to the real frameworks of the Mac it runs on, and
# a symbol that were wrongly named would fail at program start, which the release smoke
# (tools/release-smoke) and the local run check.
# usage: framework-stubs.sh DIR    (DIR is then passed to the linker as -F DIR and -L DIR)
set -eu
DIR=${1:?usage: framework-stubs.sh DIR}
mkdir -p "$DIR"
meta=$(cargo metadata --locked --format-version 1 --filter-platform aarch64-apple-darwin)
src_of() { # CRATE: the src directory of that crate in this build's dependency graph
  d=$(printf '%s' "$meta" | python3 -I -c "
import json,sys
for p in json.load(sys.stdin)['packages']:
    if p['name']=='$1': print(p['manifest_path'].rsplit('/',1)[0]+'/src')")
  [ -d "$d" ] || { echo "framework-stubs: sources of $1 not found (cargo fetch first)" >&2; exit 1; }
  echo "$d"
}
# Every identifier of a -sys crate's sources (some are declared through macros, so the extern
# items cannot be picked out reliably); a name nobody references costs nothing. A name that the
# CoreFoundation crate has is CoreFoundation's, never listed under Security, whose crate only
# uses CoreFoundation's functions.
# Only names that begin with a capital letter, or k and a capital letter, are kept: the frameworks'
# symbols all do, while lower-case identifiers of the crates (read, write, socket, ...) are libc
# names that must keep binding to libSystem.
ids_of() { grep -rhoE '\b[A-Za-z_][A-Za-z0-9_]{2,}' "$(src_of "$1")" | grep -E '^k?[A-Z][A-Za-z0-9_]*$' | sort -u; }
cf_names=$(ids_of core-foundation-sys)
sec_names=$(ids_of security-framework-sys | grep -vxF "$cf_names")
emit() { # FRAMEWORK NAMES
  mkdir -p "$DIR/$1.framework"
  {
    echo '--- !tapi-tbd'
    echo 'tbd-version:     4'
    echo 'targets:         [ x86_64-macos, arm64-macos, arm64e-macos ]'
    echo "install-name:    '/System/Library/Frameworks/$1.framework/Versions/A/$1'"
    echo 'current-version: 1'
    echo 'exports:'
    echo '  - targets:         [ x86_64-macos, arm64-macos, arm64e-macos ]'
    printf '%s\n' "$2" | sed 's/.*/_&/' | awk 'BEGIN { printf "    symbols:         [ " } { printf "%s%s", (NR > 1 ? ",\n                       " : ""), $0 } END { print " ]" }'
    echo '...'
  } > "$DIR/$1.framework/$1.tbd"
}
# libiconv: the Rust standard library for macOS links it (the libc crate's #[link(name = "iconv")]);
# zig ships a stub for libSystem only. It exports the three functions of the iconv(3) interface.
cat > "$DIR/libiconv.tbd" <<'TBD'
--- !tapi-tbd
tbd-version:     4
targets:         [ x86_64-macos, arm64-macos, arm64e-macos ]
install-name:    '/usr/lib/libiconv.2.dylib'
current-version: 7
exports:
  - targets:         [ x86_64-macos, arm64-macos, arm64e-macos ]
    symbols:         [ _iconv, _iconv_close, _iconv_open ]
...
TBD
emit Security "$sec_names"
emit CoreFoundation "$cf_names"
