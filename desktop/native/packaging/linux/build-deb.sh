#!/bin/sh
# Builds a .deb (Debian, Ubuntu, Mint, Pop!_OS) from the release binary into target/deb.
# Run build-rpm.sh's cargo step first, or pass SKIP_BUILD=1 when the binary already exists.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
[ "${SKIP_BUILD:-}" = 1 ] || cargo build --release -p watcher --manifest-path "$root/Cargo.toml"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)
pkg=$(mktemp -d)
trap 'rm -rf "$pkg"' EXIT
chmod 755 "$pkg"
install -Dm755 "$root/target/release/watcher" "$pkg/usr/bin/watcher"
install -Dm644 "$here/watcher.desktop" "$pkg/usr/share/applications/watcher.desktop"
install -Dm644 "$here/watcher.desktop" "$pkg/etc/xdg/autostart/watcher.desktop"
sed -i 's/^Exec=.*/Exec=watcher/' "$pkg/etc/xdg/autostart/watcher.desktop"
install -Dm644 "$root/native/icons/128x128.png" "$pkg/usr/share/icons/hicolor/128x128/apps/watcher.png"
install -Dm644 "$root/native/icons/128x128@2x.png" "$pkg/usr/share/icons/hicolor/256x256/apps/watcher.png"
mkdir -p "$pkg/DEBIAN"
echo /etc/xdg/autostart/watcher.desktop > "$pkg/DEBIAN/conffiles"
cat > "$pkg/DEBIAN/control" <<CONTROL
Package: watcher
Version: $version
Section: utils
Priority: optional
Architecture: amd64
Maintainer: Watcher <https://github.com/samarthdesigns/watcher>
Homepage: https://github.com/samarthdesigns/watcher
Depends: libc6 (>= 2.35), libasound2 | libasound2t64, libfontconfig1, libfreetype6, libharfbuzz0b, libxkbcommon-x11-0, libegl1, libgl1, libx11-xcb1, libxcursor1, libxi6, libxrandr2
Description: See which AI agent sessions need you
 Watcher lives in the system tray and shows your Claude, Codex, Cursor and
 Antigravity sessions: which ones need you, which are ready for review, and
 which are still running.
CONTROL
mkdir -p "$root/target/deb"
out="$root/target/deb/watcher_${version}_amd64.deb"
dpkg-deb --root-owner-group --build "$pkg" "$out" >/dev/null
echo "$out"
