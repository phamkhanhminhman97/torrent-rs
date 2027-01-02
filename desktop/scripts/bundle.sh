#!/bin/sh
# SPDX-FileCopyrightText: 2026 The superseedr Contributors
# SPDX-License-Identifier: GPL-3.0-or-later

# Builds torrent-rust.app into dist/, signed for this Mac only. It needs Rust and nothing from npm.
set -eu
cd "$(dirname "$0")/../app"
# .cargo/config.toml can only name a folder relative to this repository, which depends on where it is.
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/Library/Caches/torrent-rust/target}"
cargo build --release
target="$(cargo metadata --format-version 1 --no-deps | sed 's/.*"target_directory":"\([^"]*\)".*/\1/')"
version="$(cargo pkgid | sed 's/.*[#@]//')"
app="../dist/torrent-rust.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$target/release/torrent-rust" "$app/Contents/MacOS/torrent-rust"
cp -R icons/icon.icns lproj/ ../../LICENSE "$app/Contents/Resources/"
cp Info.plist "$app/Contents/Info.plist"
plutil -replace CFBundleShortVersionString -string "$version" "$app/Contents/Info.plist"
plutil -replace CFBundleVersion -string "$version" "$app/Contents/Info.plist"
# Without a certificate, macOS tells builds apart by their contents, and each update would be another
# app to it that has to ask for every permission again. This rule makes every build with our
# identifier the same app.
id="$(plutil -extract CFBundleIdentifier raw "$app/Contents/Info.plist")"
codesign --force --sign - --options runtime -r="designated => identifier \"$id\"" "$app"
codesign --verify --strict "$app"
echo "built dist/torrent-rust.app $version"
