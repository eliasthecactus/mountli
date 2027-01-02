#!/usr/bin/env bash
# Builds Mountli for the Mac and the iPhone with its part for Finder and the Files app, or the small app that proves it.
#   scripts/apple.sh mac [--debug]   signed with the team in MOUNTLI_TEAM, because macOS loads no other extension
#   scripts/apple.sh test            tests Finder with the real extension, from inside a debug build of the app
#   scripts/apple.sh app             Mountli for the simulator, without signing
#   scripts/apple.sh phone           the small app for the simulator
#   scripts/apple.sh check           the same, and then it uses the folder in the running simulator
set -euo pipefail
cd "$(dirname "$0")/.."
libraries="${CARGO_TARGET_DIR:-$PWD/target}"
products="$libraries/apple"
identity="${MOUNTLI_IDENTITY:-Apple Development}"
case "${1:-}" in
  mac | test) target=aarch64-apple-darwin scheme=FilesMac sdk=macosx destination='platform=macOS,arch=arm64'
    signing=(CODE_SIGN_STYLE=Manual "CODE_SIGN_IDENTITY=$identity"
      "DEVELOPMENT_TEAM=${MOUNTLI_TEAM:?the number of your team at Apple}") ;;
  app | phone | check) target=aarch64-apple-ios-sim scheme=ProofPhone sdk=iphonesimulator destination='generic/platform=iOS Simulator'
    signing=(CODE_SIGN_IDENTITY=-) ;;
  *) sed -n '2,7p' "$0"; exit 2 ;;
esac

export IPHONEOS_DEPLOYMENT_TARGET=16.0 MACOSX_DEPLOYMENT_TARGET=13.0
cargo build -p mountli-apple --features swift --release --locked --target "$target"
cargo run -q -p mountli-ffi --features bindings --bin bindings --locked -- generate \
  --language swift --no-format --out-dir apple/generated "$libraries/$target/release/libmountli_apple.a"
mv apple/generated/mountli_appleFFI.modulemap apple/generated/module.modulemap
export MOUNTLI_LIBRARIES="$libraries" MOUNTLI_APPLE="$PWD/apple"
if [ "$1" = app ]; then
  project=src-tauri/gen/apple
  [ -f "$project/project.yml" ] || npm run --silent tauri ios init -- --ci --skip-targets-install
  grep -q app.yml "$project/project.yml" || sed -i '' '1i\
include: [../../../apple/app.yml]
' "$project/project.yml"
  (cd "$project" && xcodegen generate --quiet)
  exec npm run --silent tauri ios build -- --ci --debug --target aarch64-sim
fi
xcodegen generate --quiet --spec apple/project.yml
xcodebuild -quiet -project apple/Mountli.xcodeproj -scheme "$scheme" -sdk "$sdk" -destination "$destination" \
  -configuration Release -derivedDataPath "$products" "${signing[@]}" build
# Everything has to be inside the extension. The simulator would forgive a library outside, a real device does not.
inside() {
  if otool -L "$1" | grep mountli_; then
    echo "The extension needs a library that is not part of it." >&2
    exit 1
  fi
}

if [ "$1" = phone ] || [ "$1" = check ]; then
  app="$products/Build/Products/Release-iphonesimulator/Mountli Proof.app"
  inside "$app/PlugIns/Mountli Files.appex/Mountli Files"
  echo "$app"
  [ "$1" = check ] || exit 0
  simulator="${MOUNTLI_SIMULATOR:-booted}" report="$products/check.log"
  cargo build -q -p mountli-testserver --locked
  "$libraries/debug/mountli-testserver" 127.0.0.1:8719 & server=$!
  launch=
  trap 'kill $server $launch 2>/dev/null || true' EXIT
  xcrun simctl install "$simulator" "$app"
  xcrun simctl addmedia "$simulator" src-tauri/icons/icon.png
  xcrun simctl privacy "$simulator" grant photos ch.benavo.mountli.proof
  # Apple's tool writes this in the form from before there were "selected photos", and iOS takes that as no answer.
  sqlite3 "$(xcrun simctl getenv "$simulator" HOME)/Library/TCC/TCC.db" \
    "UPDATE access SET auth_version = 2 WHERE client = 'ch.benavo.mountli.proof'"
  launch() {
    shown=0
    SIMCTL_CHILD_MOUNTLI_CHECK=http://127.0.0.1:8719/ xcrun simctl launch --console --terminate-running-process \
      "$simulator" ch.benavo.mountli.proof >"$report" 2>&1 & launch=$!
  }
  # Each step is shown at once, so that a run that is ended from outside says how far it got.
  show() {
    local new
    new=$(grep 'mountli: ' "$report" | tail -n "+$((shown + 1))") || true
    if [ -n "$new" ]; then echo "$new"; shown=$((shown + $(wc -l <<<"$new"))); fi
  }
  launch
  for second in $(seq 900); do
    show
    if grep -qE 'mountli: (works|failed)' "$report" || ! kill -0 $launch 2>/dev/null; then break; fi
    # A new simulator sometimes never opens the app, or never adds its folder. Everything after that has to work at once.
    if [ $((second % 180)) = 0 ] && ! grep -q 'mountli: the folder is added' "$report"; then
      echo "no folder after three minutes, once more"
      kill $launch 2>/dev/null || true
      launch
    fi
    sleep 1
  done
  show
  [ "$shown" != 0 ] || tail -5 "$report"
  if grep -q 'mountli: works' "$report"; then
    # The app takes its folder away before it ends.
    for _ in $(seq 20); do kill -0 $launch 2>/dev/null || break; sleep 1; done
    exit 0
  fi
  # What the extension said, and what the system wanted from it.
  xcrun simctl spawn "$simulator" log show --last 20m --info --style compact \
    --predicate 'subsystem == "ch.benavo.mountli" OR (process == "fileproviderd" AND eventMessage CONTAINS "mountli")' \
    | tail -200 || true
  exit 1
fi

profile=release flags=(--release) tauri=()
if [ "$1" = test ] || [ "${2:-}" = --debug ]; then profile=debug flags=() tauri=(--debug); fi
npm run --silent tauri -- build --ci --bundles app ${tauri[@]+"${tauri[@]}"} -- --locked
cargo build -p mountli --locked ${flags[@]+"${flags[@]}"}
app="$libraries/$profile/bundle/macos/Mountli.app"
extension="$app/Contents/PlugIns/Mountli Files.appex"
inside "$products/Build/Products/Release/Mountli Files.appex/Contents/MacOS/Mountli Files"
mkdir -p "$app/Contents/PlugIns"
rm -rf "$extension"
cp -R "$products/Build/Products/Release/Mountli Files.appex" "$extension"
# The same program for the command line, which only reaches Finder as a part of the app.
cp "$libraries/$profile/mountli" "$app/Contents/MacOS/mountli"
# The folder that the app and the extension share. Its name contains the team, so it is not in the sources.
group="$MOUNTLI_TEAM.ch.benavo.mountli"
plutil -replace MountliGroup -string "$group" "$app/Contents/Info.plist"
rights="$products/app.entitlements"
plutil -create xml1 "$rights"
plutil -insert 'com\.apple\.security\.application-groups' -json "[\"$group\"]" "$rights"
parts=("$app/Contents/MacOS/mountli")
if [ "$1" = test ]; then
  tests=$(cargo test -p mountli-system --test finder --no-run --locked --message-format=json |
    grep '"name":"finder"' | sed -n 's/.*"executable":"\([^"]*\)".*/\1/p')
  cp "$tests" "$app/Contents/MacOS/finder-test"
  parts+=("$app/Contents/MacOS/finder-test")
fi
# From the inside to the outside. The extension already has its signature. All programs say that they are Mountli:
# otherwise, the keychain would ask before the command line may read what the app has written.
for part in "${parts[@]}" "$app"; do
  codesign --force --options runtime --timestamp=none --identifier ch.benavo.mountli \
    --sign "$identity" --entitlements "$rights" "$part"
done
codesign --verify --deep --strict "$app"
if [ "$1" = test ]; then
  # Otherwise, macOS only knows an app that somebody has opened in Finder.
  /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f -R -trusted "$app"
  # The tests do not touch the keychain of the person who runs them.
  export MOUNTLI_KEY_FILE="${TMPDIR:-/tmp}/mountli-finder-test/key"
  mkdir -p "$(dirname "$MOUNTLI_KEY_FILE")"
  exec "$app/Contents/MacOS/finder-test" --ignored --nocapture --test-threads=1 "${@:2}"
fi
echo "$app"
