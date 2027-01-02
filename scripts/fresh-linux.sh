#!/usr/bin/env bash
# Installs the package from the folder `packages` in a container with a fresh system, and starts the app. A second time
# from the AppImage, which brings its own libraries. Used by .github/workflows/packages.yml, which also lends its Node.js.
set -euo pipefail
if command -v apt-get > /dev/null; then
  export DEBIAN_FRONTEND=noninteractive
  apt-get update -qq
  apt-get install -y -qq --no-install-recommends xvfb xauth ./packages/*.deb > /dev/null
else
  dnf install -y -q xorg-x11-server-Xvfb xorg-x11-xauth which ./packages/*.rpm > /dev/null
fi
mountli --version
mountli status --examples
command -v fusermount3
xvfb-run -a node tests/smoke/run.mjs /usr/bin/mountli-app
# A container has no FUSE for the file itself.
export APPIMAGE_EXTRACT_AND_RUN=1
cp packages/*.AppImage /tmp/Mountli.AppImage
chmod +x /tmp/Mountli.AppImage
xvfb-run -a node tests/smoke/run.mjs /tmp/Mountli.AppImage
