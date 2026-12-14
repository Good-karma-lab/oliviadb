#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# usage: new-dir.sh CARGO_TARGET_DIR DIR: DIR laid out as a release archive from a release build
# (cargo build --release -p oliviadb-server -p oliviadb-ops -p oliviadb-dli-lib).
set -eu
T=${1:?usage: new-dir.sh CARGO_TARGET_DIR DIR}/release
D=${2:?}
here=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$D"
for f in oliviadb-server oliviadb; do cp "$T/$f" "$D/$f"; done
cp "$T"/liboliviadb_dli.dylib "$D/" 2>/dev/null || cp "$T"/liboliviadb_dli.so "$D/"
cp "$here/open/crates/oliviadb-dli-ffi/include/oliviadb_dli.h" "$D/"
