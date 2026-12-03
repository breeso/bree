#!/usr/bin/env bash
# Build libbree.a, the engine as a C library, for bree-go and other cgo
# users. Writes target/libbree/libbree.a and target/libbree/bree.h and
# prints the directory, so it can go straight into CGO_LDFLAGS:
#
#   export CGO_LDFLAGS="-L$(scripts/libbree.sh)"
#
# Needs Rust 1.99 and objcopy (from binutils). Linux only for now.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
target="${CARGO_TARGET_DIR:-$root/target}"
out="$target/libbree"

cargo build --profile ffi --locked --manifest-path "$root/Cargo.toml" -p bree-ffi >&2
mkdir -p "$out"
# Go refuses to link archives that carry LLVM bitcode, which Rust's standard
# library ships with. cgo only needs the machine code.
objcopy --remove-section=.llvmbc --remove-section=.llvmcmd "$target/ffi/libbree.a" "$out/libbree.a"
cp "$root/crates/bree-ffi/include/bree.h" "$out/bree.h"
echo "$out"
