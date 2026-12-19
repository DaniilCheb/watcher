#!/bin/bash
# Exercise the exact replacement logic without quitting or launching any apps.
set -euo pipefail
cd "$(dirname "$0")/.."
root="$(mktemp -d)"
trap 'rm -rf "$root"' EXIT
swiftc scripts/replace-app.swift -o "$root/replace"
mkdir "$root/Example Folder" "$root/stage"
app="$root/Example Folder/Watcher.app"
new="$root/stage/Watcher.app"

fixture() {
    mkdir -p "$1/Contents/MacOS"
    cp Support/Info.plist "$1/Contents/Info.plist"
    printf '%s\n' "$2" > "$1/Contents/MacOS/Watcher"
    chmod +x "$1/Contents/MacOS/Watcher"
}

refuse() {
    if "$root/replace" build "$app" "$new" 2>/dev/null; then
        echo "Unexpected replacement of $app" >&2
        exit 1
    fi
}

fixture "$new" first
fixture "$app" unrelated
plutil -replace CFBundleIdentifier -string other.watcher "$app/Contents/Info.plist"
refuse
grep -qx unrelated "$app/Contents/MacOS/Watcher"
mv "$app" "$root/other.app"
ln -s "$root/other.app" "$app"
refuse
[[ -L "$app" ]]
unlink "$app"

"$root/replace" build "$app" "$new"
grep -qx first "$app/Contents/MacOS/Watcher"
refuse
grep -qx first "$app/Contents/MacOS/Watcher"
fixture "$new" second
"$root/replace" build "$app" "$new"
grep -qx second "$app/Contents/MacOS/Watcher"
grep -qx first "$new/Contents/MacOS/Watcher"
echo "Installer safeguards passed."
