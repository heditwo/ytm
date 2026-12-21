#!/usr/bin/env bash
# Builds ytm and installs it for the current user, so it shows in the app launcher with its icon:
#   ~/.local/bin/ytm
#   ~/.local/share/applications/io.github.heditwo.ytm.desktop
#   ~/.local/share/icons/hicolor/{scalable,256x256}/apps/io.github.heditwo.ytm.{svg,png}
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
id=io.github.heditwo.ytm
data=${XDG_DATA_HOME:-$HOME/.local/share}

(cd "$root" && cargo build --release -p ytm)
install -Dm755 "$root/target/release/ytm" "$HOME/.local/bin/ytm"
install -Dm644 "$root/packaging/linux/$id.desktop" "$data/applications/$id.desktop"
install -Dm644 "$root/assets/icon/ytm.svg" "$data/icons/hicolor/scalable/apps/$id.svg"
install -Dm644 "$root/assets/icon/ytm-256.png" "$data/icons/hicolor/256x256/apps/$id.png"
command -v update-desktop-database >/dev/null && update-desktop-database -q "$data/applications" || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t "$data/icons/hicolor" || true
echo "Installed ytm. Make sure ~/.local/bin is on PATH."
