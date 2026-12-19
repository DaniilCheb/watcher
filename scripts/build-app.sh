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
ditto --noextattr --norsrc "$app" "$copy/Watcher.app"
codesign --verify --strict "$copy/Watcher.app"
swift scripts/replace-app.swift build "$PWD/build/Watcher.app" "$copy/Watcher.app"
# Finder may add metadata when the staged bundle moves into Documents.
if xattr -p com.apple.FinderInfo build/Watcher.app >/dev/null 2>&1; then
    xattr -d com.apple.FinderInfo build/Watcher.app
fi
codesign --verify --strict build/Watcher.app
printf '%s\n' "$PWD/build/Watcher.app"
