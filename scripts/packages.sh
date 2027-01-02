#!/usr/bin/env bash
# Builds what people download for the system that it runs on, and puts it into the folder `packages`:
#   scripts/packages.sh linux-x86_64
# On Linux, this needs the packages of scripts/linux-packages.sh.
set -euo pipefail
cd "$(dirname "$0")/.."
name=${1:?a name for the program without a window, such as linux-x86_64}
built="${CARGO_TARGET_DIR:-$PWD/target}/release"
rm -rf packages
mkdir packages
npm ci
# The program for the command line has the interface in it, and is itself a part of the packages for Linux.
npm run build
cargo build --release --locked -p mountli
case "$name" in
  windows-*)
    npm run tauri -- build --ci --bundles nsis -- --locked
    cp "$built"/bundle/nsis/*-setup.exe packages/
    7z a "packages/mountli-$name.zip" "$built/mountli.exe" ./LICENSE
    ;;
  linux-*)
    npm run tauri -- build --ci --bundles deb,rpm,appimage -- --locked
    cp "$built"/bundle/deb/*.deb "$built"/bundle/rpm/*.rpm "$built"/bundle/appimage/*.AppImage packages/
    tar -czf "packages/mountli-$name.tar.gz" -C "$built" mountli -C "$PWD" LICENSE
    ;;
  *) sed -n '2,4p' "$0"; exit 2 ;;
esac
ls -l packages
