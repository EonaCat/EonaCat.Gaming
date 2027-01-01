#!/usr/bin/env bash
# Usage: ./linux.sh install | uninstall
set -euo pipefail
CONF="${XDG_CONFIG_HOME:-$HOME/.config}/MangoHud/MangoHud.conf"
MARK="# added by EonaCat.Gaming"

case "${1:-}" in
  install)
    if command -v apt-get >/dev/null; then sudo apt-get install -y gamemode mangohud
    elif command -v dnf >/dev/null; then sudo dnf install -y gamemode mangohud
    elif command -v pacman >/dev/null; then sudo pacman -S --needed gamemode mangohud
    else echo "Install 'gamemode' and 'mangohud' with your package manager."; exit 1
    fi
    mkdir -p "$(dirname "$CONF")"
    # Keep a copy of any config you already had
    if [ -f "$CONF" ] && ! grep -q "$MARK" "$CONF"; then cp "$CONF" "$CONF.bak"; fi
    printf '%s\n' "$MARK" fps_only no_display "toggle_hud=Alt_L+F12" > "$CONF"
    echo "Done. In Steam, set each game's launch options to: gamemoderun mangohud %command%"
    ;;
  uninstall)
    if [ -f "$CONF" ] && grep -q "$MARK" "$CONF"; then
      rm "$CONF"
      if [ -f "$CONF.bak" ]; then mv "$CONF.bak" "$CONF"; fi
    fi
    echo "Config restored. Remove the Steam launch options; the packages stay installed."
    ;;
  *) echo "Usage: $0 install | uninstall"; exit 1 ;;
esac
