#!/usr/bin/env bash
# Checks that the documents provider is in the app, and that the app has one native library of Mountli and not two.
#   scripts/android-check.sh app.apk
set -euo pipefail
apk=${1:?the APK of the app}
tools=$(find "$ANDROID_HOME/build-tools" -mindepth 1 -maxdepth 1 | sort -V | tail -1)
manifest=$("$tools/aapt2" dump xmltree "$apk" --file AndroidManifest.xml)
for part in ch.benavo.mountli.files.FilesProvider android.content.action.DOCUMENTS_PROVIDER ch.benavo.mountli.files.SendJob; do
  grep -q "\"$part\"" <<< "$manifest" || { echo "$part is missing in the app" >&2; exit 1; }
done
libraries=$(unzip -Z1 "$apk" 'lib/*')
echo "$libraries"
for folder in $(cut -d/ -f2 <<< "$libraries" | sort -u); do
  ours=$(grep "^lib/$folder/libmountli" <<< "$libraries" || true)
  [ "$ours" = "lib/$folder/libmountli_app.so" ] || { echo "$folder has these libraries of Mountli: ${ours:-none}" >&2; exit 1; }
done
