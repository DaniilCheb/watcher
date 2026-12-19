#!/bin/bash
# Requires a Developer ID Application identity and a notarytool keychain profile.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -z "${WATCHER_SIGN_IDENTITY:-}" || "$WATCHER_SIGN_IDENTITY" == "-" || -z "${WATCHER_NOTARY_PROFILE:-}" ]]; then
    echo "Set WATCHER_SIGN_IDENTITY and WATCHER_NOTARY_PROFILE before releasing." >&2
    exit 1
fi
WATCHER_UNIVERSAL=1 ./scripts/build-app.sh
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
app="$stage/Watcher.app"
ditto --noextattr --norsrc build/Watcher.app "$app"
codesign --verify --strict "$app"
lipo -verify_arch arm64 x86_64 "$app/Contents/MacOS/Watcher"
ditto -c -k --keepParent "$app" "$stage/submit.zip"
xcrun notarytool submit "$stage/submit.zip" --keychain-profile "$WATCHER_NOTARY_PROFILE" --wait
xcrun stapler staple "$app"
xcrun stapler validate "$app"
spctl --assess --type execute "$app"
ditto -c -k --keepParent "$app" "$stage/Watcher.zip"
mv "$stage/Watcher.zip" build/Watcher.zip
shasum -a 256 build/Watcher.zip
