#!/bin/bash
# Usage: ./install.sh [destination folder]
set -euo pipefail

fail() { printf 'Watcher: %s\n' "$1" >&2; exit 1; }
[[ "$(uname)" == Darwin ]] || fail "this is a Mac app."
version="$(sw_vers -productVersion)"
(( ${version%%.*} >= 15 )) || fail "needs macOS 15 or later. This Mac has $version."
xcrun --find swift >/dev/null 2>&1 || fail "install Xcode or run xcode-select --install."
swift --version 2>/dev/null | grep -Eq 'Swift version ([6-9]|[1-9][0-9]+)\.' || fail "needs Swift 6 or later. Update Xcode or the Command Line Tools."

folder="${1:-/Applications}"
[[ $# -gt 0 || -w "$folder" ]] || folder="$HOME/Applications"
mkdir -p -- "$folder"
folder="$(cd -- "$folder" && pwd -P)"
app="$folder/Watcher.app"
cd "$(dirname "$0")"
swift scripts/replace-app.swift check "$app"
./scripts/build-app.sh

stage="$(mktemp -d "$folder/.watcher-install.XXXXXX")"
trap 'rm -rf "$stage"' EXIT
ditto --noextattr --norsrc build/Watcher.app "$stage/Watcher.app"
codesign --verify --strict "$stage/Watcher.app"
swift scripts/replace-app.swift install "$app" "$stage/Watcher.app"
open "$app"
printf 'Installed %s. Look for it in the menu bar.\n' "$app"
