#!/usr/bin/env bash
# Runs the tests of the Android folder in a running emulator, and says which one failed and why. Needs the native
# library from scripts/android.sh, and a fresh mountli-testserver on this computer.
set -uo pipefail
cd "$(dirname "$0")/.."
gradle -p android :files:connectedDebugAndroidTest
result=$?
adb logcat -d -s mountli-proof:I mountli:W
[ "$result" = 0 ] || adb logcat -d -b crash | tail -60
find android/files/build/outputs/androidTest-results -name '*.xml' -exec grep -hE -A4 '<testcase|<failure' {} +
exit $result
