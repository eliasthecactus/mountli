#!/usr/bin/env bash
# Makes the native library of the Android documents provider and its Kotlin side.
#   scripts/android.sh x86_64     for the emulator on most computers
#   scripts/android.sh aarch64    for phones, and for the emulator on a Mac
set -euo pipefail
cd "$(dirname "$0")/.."
case "${1:-}" in
  x86_64) folder=x86_64 ;;
  aarch64) folder=arm64-v8a ;;
  *) sed -n '2,4p' "$0"; exit 2 ;;
esac
target="$1-linux-android"
tools=$(echo "${NDK_HOME:?the folder of the Android NDK}"/toolchains/llvm/prebuilt/*/bin)
name=${target//-/_}
# 26 is Android 8, the oldest one that Mountli supports.
export "CC_$name=$tools/${target}26-clang" "CXX_$name=$tools/${target}26-clang++" "AR_$name=$tools/llvm-ar"
export "CARGO_TARGET_$(echo "$name" | tr '[:lower:]' '[:upper:]')_LINKER=$tools/${target}26-clang"
cargo build -p mountli-ffi --lib --release --locked --target "$target"
built="${CARGO_TARGET_DIR:-$PWD/target}/$target/release"
generated=android/files/generated
mkdir -p "$generated/libraries/$folder"
cp "$built/libmountli_ffi.so" "$generated/libraries/$folder/"
# The finished library is stripped, but the static one still knows its functions.
cargo run -q -p mountli-ffi --features bindings --bin bindings --locked -- generate \
  --language kotlin --no-format --out-dir "$generated/kotlin" "$built/libmountli_ffi.a"
