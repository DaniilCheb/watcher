#!/bin/bash
# Builds and signs build/Watcher.app. Installs nothing.
set -euo pipefail
cd "$(dirname "$0")/.."
flags=(-c release --scratch-path "$HOME/Library/Caches/watcher-build")
if [[ "${WATCHER_UNIVERSAL:-0}" == 1 ]]; then
    flags+=(--arch arm64 --arch x86_64)
fi
swift build "${flags[@]}" --product Watcher
binary="$(swift build "${flags[@]}" --show-bin-path)/Watcher"
mkdir -p build
stage="$(mktemp -d)"
copy="$(mktemp -d "$PWD/build/.watcher-build.XXXXXX")"
trap 'rm -rf "$stage" "$copy"' EXIT
app="$stage/Watcher.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp -X "$binary" "$app/Contents/MacOS/Watcher"
cp -X Support/Info.plist "$app/Contents/Info.plist"
cp -X Support/Watcher.icns "$app/Contents/Resources/"
cp -RX Support/Fonts "$app/Contents/Resources/"
cp -X LICENSE "$app/Contents/Resources/"

identity="${WATCHER_SIGN_IDENTITY:--}"
sign=(--force --sign "$identity" --identifier local.watcher.app)
if [[ "$identity" != "-" ]]; then sign+=(--options runtime --timestamp); fi
codesign "${sign[@]}" "$app"
codesign --verify --strict "$app"
ditto --noextattr --norsrc "$app" "$copy/Watcher.app"
swift scripts/replace-app.swift build "$PWD/build/Watcher.app" "$copy/Watcher.app"
# iCloud and Finder can tag anything in Documents at any moment, and --strict rejects those tags.
# The strict check ran above, outside Documents. This one still catches a damaged or altered copy.
# install.sh and release.sh copy the app without tags and check it strictly again.
codesign --verify build/Watcher.app
printf '%s\n' "$PWD/build/Watcher.app"
