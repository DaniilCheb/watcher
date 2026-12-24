#!/bin/sh
# Builds a portable tar.gz for any other Linux (Arch, openSUSE, ...) into target/tar.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
[ "${SKIP_BUILD:-}" = 1 ] || cargo build --release -p watcher --manifest-path "$root/Cargo.toml"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
dir="$work/watcher-$version"
mkdir -p "$dir"
cp "$root/target/release/watcher" "$here/watcher.desktop" "$here/install.sh" "$dir/"
cp "$root/native/icons/128x128.png" "$dir/watcher-128.png"
cp "$root/native/icons/128x128@2x.png" "$dir/watcher-256.png"
chmod 755 "$dir/watcher" "$dir/install.sh"
mkdir -p "$root/target/tar"
out="$root/target/tar/watcher-$version-linux-x86_64.tar.gz"
tar -C "$work" -czf "$out" "watcher-$version"
echo "$out"
