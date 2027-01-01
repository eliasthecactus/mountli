#!/usr/bin/env bash
# Makes the Android project of the app and puts its window and the documents provider into it. Afterwards the app can
# be built:
#   npm run tauri android build
set -euo pipefail
cd "$(dirname "$0")/.."
project=src-tauri/gen/android
[ -d "$project" ] || npm run tauri android init -- --ci --skip-targets-install
cp android/app/MainActivity.kt "$project/app/src/main/java/ch/benavo/mountli/"
scripts/android.sh
if ! grep -q "':files'" "$project/settings.gradle"; then
  cat >> "$project/settings.gradle" <<'END'

include ':files'
project(':files').projectDir = file('../../../android/files')
END
  cat >> "$project/app/build.gradle.kts" <<'END'

dependencies {
    implementation(project(":files"))
}
END
fi
