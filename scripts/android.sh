#!/usr/bin/env bash
# Makes the Kotlin side of the functions in crates/ffi, for the documents provider of Android.
#   scripts/android.sh            only that: the app brings the functions in its own library
#   scripts/android.sh x86_64     also a library for the tests, in the emulator on most computers
#   scripts/android.sh aarch64    the same for a phone, and for the emulator on a Mac
set -euo pipefail
cd "$(dirname "$0")/.."
case "${1:-}" in
  "") folder= ;;
  x86_64) folder=x86_64 ;;
  aarch64) folder=arm64-v8a ;;
  *) sed -n '2,5p' "$0"; exit 2 ;;
esac
generated=android/files/generated
cargo run -q -p mountli-ffi --features bindings --bin bindings --locked -- generate \
  --language kotlin --no-format --out-dir "$generated/kotlin" --features device src:mountli-ffi
[ -n "$folder" ] || exit 0

target="$1-linux-android"
tools=$(echo "${NDK_HOME:?the folder of the Android NDK}"/toolchains/llvm/prebuilt/*/bin)
name=${target//-/_}
# 26 is Android 8, the oldest one that Mountli supports.
export "CC_$name=$tools/${target}26-clang" "CXX_$name=$tools/${target}26-clang++" "AR_$name=$tools/llvm-ar"
export "CARGO_TARGET_$(echo "$name" | tr '[:lower:]' '[:upper:]')_LINKER=$tools/${target}26-clang"
cargo build -p mountli-ffi --features device --lib --release --locked --target "$target"
mkdir -p "$generated/libraries/$folder"
# Kotlin looks for the library of the app, see crates/ffi/uniffi.toml.
cp "${CARGO_TARGET_DIR:-$PWD/target}/$target/release/libmountli_ffi.so" "$generated/libraries/$folder/libmountli_app.so"
