#!/usr/bin/env bash
# Lets the official library of Cryptomator and Mountli work on the same vaults. Needs Java 25 and Maven.
set -euo pipefail
cd "$(dirname "$0")"
work="${CARGO_TARGET_DIR:-$(git rev-parse --show-toplevel)/target}/test-vault"
mvn --batch-mode --quiet dependency:copy-dependencies -DincludeScope=runtime -DoutputDirectory="$work/library"
MOUNTLI_CRYPTOFS="$work/library" cargo test -p mountli-storage --test cryptofs --locked -- --ignored --nocapture
