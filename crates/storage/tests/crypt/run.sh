#!/usr/bin/env bash
# Lets the real rclone and Mountli work on the same encrypted folders. MOUNTLI_RCLONE names a program that is already
# there. Without it, this fetches the version that the fixed test vectors come from.
set -euo pipefail
cd "$(dirname "$0")"
version=1.76.1
if [ -z "${MOUNTLI_RCLONE:-}" ]; then
  case "$(uname -s) $(uname -m)" in
    "Linux x86_64") system=linux-amd64 sum=76e009a1d5d9325eeec3f9e0f6140c48f7b06a8cc66cec4d8ce8f1024ffa6c31 ;;
    "Linux aarch64") system=linux-arm64 sum=3eef4b7ed3f71f9d8c37ab63939caafb35f61441819bb91c53b4ce5c1181c698 ;;
    "Darwin arm64") system=osx-arm64 sum=f8a11796fca19cf93e8f2ea9975c63ce976b48975af3f3ccf734441479eac292 ;;
    *) echo "no rclone for this system, set MOUNTLI_RCLONE" >&2 && exit 1 ;;
  esac
  work="${CARGO_TARGET_DIR:-$(git rev-parse --show-toplevel)/target}/test-crypt"
  mkdir -p "$work"
  name="rclone-v$version-$system"
  curl --fail --silent --show-error --location --output "$work/$name.zip" \
    "https://downloads.rclone.org/v$version/$name.zip"
  echo "$sum  $work/$name.zip" | shasum -a 256 --check --quiet
  unzip -q -o -j "$work/$name.zip" "$name/rclone" -d "$work"
  MOUNTLI_RCLONE="$work/rclone"
fi
export MOUNTLI_RCLONE
"$MOUNTLI_RCLONE" --config /dev/null version | head -n 1
cargo test -p mountli-storage --test rclone --locked -- --ignored --nocapture
