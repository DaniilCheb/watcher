#!/bin/sh
# Installs Watcher for this user only (no sudo): ./install.sh   Remove it: ./install.sh --remove
set -eu
here=$(cd "$(dirname "$0")" && pwd)
bin="$HOME/.local/bin"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
auto="${XDG_CONFIG_HOME:-$HOME/.config}/autostart"
if [ "${1:-}" = "--remove" ]; then
    rm -f "$bin/watcher" "$data/applications/watcher.desktop" "$auto/watcher.desktop" \
        "$data/icons/hicolor/128x128/apps/watcher.png" "$data/icons/hicolor/256x256/apps/watcher.png"
    echo "Watcher removed. Your settings stay in $data/Watcher."
    exit 0
fi
install -Dm755 "$here/watcher" "$bin/watcher"
install -Dm644 "$here/watcher-128.png" "$data/icons/hicolor/128x128/apps/watcher.png"
install -Dm644 "$here/watcher-256.png" "$data/icons/hicolor/256x256/apps/watcher.png"
mkdir -p "$data/applications" "$auto"
sed "s|^Exec=watcher|Exec=$bin/watcher|" "$here/watcher.desktop" > "$data/applications/watcher.desktop"
sed "s|^Exec=.*|Exec=$bin/watcher|" "$here/watcher.desktop" > "$auto/watcher.desktop"
echo "Watcher installed. Open it from your app menu; it also starts when you sign in."
