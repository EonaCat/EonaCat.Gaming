#!/bin/sh
# Usage: ./mac.sh on | off
case "${1:-}" in
  on)  launchctl setenv MTL_HUD_ENABLED 1 && echo "FPS HUD on. Restart your game." ;;
  off) launchctl unsetenv MTL_HUD_ENABLED && echo "FPS HUD off. Restart your game." ;;
  *)   echo "Usage: $0 on | off"; exit 1 ;;
esac
