#!/usr/bin/env bash
# What a Debian or Ubuntu system needs to build the app of Mountli.
set -euo pipefail
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  build-essential curl file fuse3 patchelf pkg-config xdg-utils xvfb \
  libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev
