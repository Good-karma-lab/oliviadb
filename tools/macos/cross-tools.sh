#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# Installs the tools that build, inspect and sign the macOS archives on a Linux host
# (OliviaDB/oliviadb#372), each pinned by version and SHA-256: zig (the linker and C compiler
# for the Apple targets), cargo-zigbuild, and rcodesign (apple-codesign: signing, notarisation,
# verification) into $TOOLS (default $HOME/.oliviadb-macos-tools), and prints nothing else.
# Needs curl, tar, xz and a Rust toolchain. Add "$TOOLS/bin" to PATH afterwards.
set -eu
ZIG=0.16.0
ZIGBUILD=0.25.0
RCODESIGN=0.29.0
TOOLS=${TOOLS:-$HOME/.oliviadb-macos-tools}
case "$(uname -m)" in
  x86_64)
    zig_sha=70e49664a74374b48b51e6f3fdfbf437f6395d42509050588bd49abe52ba3d00
    rc_sha=dbe85cedd8ee4217b64e9a0e4c2aef92ab8bcaaa41f20bde99781ff02e600002 ;;
  aarch64|arm64)
    zig_sha=ea4b09bfb22ec6f6c6ceac57ab63efb6b46e17ab08d21f69f3a48b38e1534f17
    rc_sha=4af92c87ddf52f5f2d1258a3b4e56c7dcb8f1b2468df744976c5f139e031961f ;;
  *) echo "cross-tools: unsupported host $(uname -m)" >&2; exit 1 ;;
esac
arch=$(uname -m); [ "$arch" = arm64 ] && arch=aarch64
mkdir -p "$TOOLS/bin"
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
fetch() { # URL SHA256 FILE
  curl -fsSL --retry 3 -o "$3" "$1"
  [ "$(sha256sum "$3" | cut -d' ' -f1)" = "$2" ] || { echo "cross-tools: checksum mismatch for $1" >&2; exit 1; }
}
if [ "$("$TOOLS/zig/zig" version 2>/dev/null)" != "$ZIG" ]; then
  rm -rf "$TOOLS/zig"
  fetch "https://ziglang.org/download/$ZIG/zig-$arch-linux-$ZIG.tar.xz" "$zig_sha" "$T/zig.tar.xz"
  mkdir -p "$TOOLS/zig" && tar -xJf "$T/zig.tar.xz" -C "$TOOLS/zig" --strip-components=1
fi
ln -sf "$TOOLS/zig/zig" "$TOOLS/bin/zig"
if [ ! -x "$TOOLS/bin/rcodesign" ]; then
  fetch "https://github.com/indygreg/apple-platform-rs/releases/download/apple-codesign/$RCODESIGN/apple-codesign-$RCODESIGN-$arch-unknown-linux-musl.tar.gz" "$rc_sha" "$T/rc.tgz"
  mkdir "$T/rc" && tar -xzf "$T/rc.tgz" -C "$T/rc" --strip-components=1
  install -m 755 "$T/rc/rcodesign" "$TOOLS/bin/rcodesign"
fi
if [ ! -x "$TOOLS/bin/cargo-zigbuild" ]; then
  cargo install --locked --version "$ZIGBUILD" --root "$TOOLS" cargo-zigbuild >&2
fi
