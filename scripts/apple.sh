#!/usr/bin/env bash
# Builds the File Provider extension with the small app that proves it.
#   scripts/apple.sh mac      signed with the team in MOUNTLI_TEAM, because macOS loads no other extension
#   scripts/apple.sh phone    for the simulator, without signing
set -euo pipefail
cd "$(dirname "$0")/.."
libraries="${CARGO_TARGET_DIR:-$PWD/target}"
products="$libraries/apple"
case "${1:-}" in
  mac) target=aarch64-apple-darwin scheme=ProofMac sdk=macosx suffix= destination='platform=macOS,arch=arm64'
    signing=(CODE_SIGN_STYLE=Manual "CODE_SIGN_IDENTITY=${MOUNTLI_IDENTITY:-Apple Development}"
      "DEVELOPMENT_TEAM=${MOUNTLI_TEAM:?the number of your team at Apple}") ;;
  phone) target=aarch64-apple-ios-sim scheme=ProofPhone sdk=iphonesimulator suffix=-iphonesimulator destination='generic/platform=iOS Simulator'
    signing=(CODE_SIGN_IDENTITY=-) ;;
  *) sed -n '2,4p' "$0"; exit 2 ;;
esac
export MACOSX_DEPLOYMENT_TARGET=13.0 IPHONEOS_DEPLOYMENT_TARGET=16.0
cargo build -p mountli-ffi --lib --release --locked --target "$target"
cargo run -q -p mountli-ffi --features bindings --bin bindings --locked -- generate \
  --language swift --no-format --out-dir apple/generated "$libraries/$target/release/libmountli_ffi.a"
mv apple/generated/mountli_ffiFFI.modulemap apple/generated/module.modulemap
xcodegen generate --quiet --spec apple/project.yml
xcodebuild -quiet -project apple/Mountli.xcodeproj -scheme "$scheme" -sdk "$sdk" -destination "$destination" \
  -configuration Release -derivedDataPath "$products" "${signing[@]}" \
  MOUNTLI_LIBRARIES="$libraries" MOUNTLI_PROFILE=release build
app=$(find "$products/Build/Products" -maxdepth 2 -name 'Mountli Proof.app' -path "*/Release${suffix}/*")
# Everything has to be inside the extension. The simulator would forgive a library outside, a real device does not.
if otool -L "$(find "$app" -type f -name 'Mountli Files')" | grep mountli_ffi; then
  echo "The extension needs a library that is not part of it." >&2
  exit 1
fi
echo "$app"
