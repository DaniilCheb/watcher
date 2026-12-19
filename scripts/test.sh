#!/bin/bash
# Runs the tests. Builds outside Documents, where macOS adds file metadata that breaks signing.
set -euo pipefail
cd "$(dirname "$0")/.."
swift test --scratch-path "$HOME/Library/Caches/watcher-build" "$@"
