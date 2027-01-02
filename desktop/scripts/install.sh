#!/bin/sh
# SPDX-FileCopyrightText: 2026 The superseedr Contributors
# SPDX-License-Identifier: GPL-3.0-or-later

# Builds the app, puts it in Applications and opens it.
set -eu
cd "$(dirname "$0")/.."
command -v cargo > /dev/null || { echo "Rust is missing: brew install rust"; exit 1; }
sh scripts/bundle.sh
# The running app saves before it ends, which may take up to 25 seconds.
pkill -x torrent-rust || true
while pgrep -x torrent-rust > /dev/null; do sleep 1; done
ditto "dist/torrent-rust.app" "/Applications/torrent-rust.app"
open "/Applications/torrent-rust.app"
