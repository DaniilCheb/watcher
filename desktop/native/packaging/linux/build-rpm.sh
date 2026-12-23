#!/bin/sh
# Builds the release binary and an RPM in target/rpm.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
cargo build --release -p watcher --manifest-path "$root/Cargo.toml"
src=$(mktemp -d)
trap 'rm -rf "$src"' EXIT
cp "$root/target/release/watcher" "$here/watcher.desktop" "$src/"
cp "$root/native/icons/128x128.png" "$src/watcher-128.png"
cp "$root/native/icons/128x128@2x.png" "$src/watcher-256.png"
rpmbuild -bb --define "_sourcedir $src" --define "_rpmdir $root/target/rpm" --define "_topdir $src/rpm" "$here/watcher.spec"
find "$root/target/rpm" -name '*.rpm'
