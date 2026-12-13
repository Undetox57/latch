#!/usr/bin/env bash
set -euo pipefail

pkill -f "latch daemon" || true
pkill -f "latchctl daemon" || true
for bin in latch latchctl latch-lock latch-watchdog latch-editor; do
  sudo rm -f "/usr/local/bin/$bin"
done
rm -f "$HOME/.local/share/applications/latch-editor.desktop"

echo "Latch kaldirildi."
echo "Kullanici ayarlari ve PAM profili korundu:"
echo "  ${XDG_CONFIG_HOME:-$HOME/.config}/latch"
echo "  /etc/pam.d/latch"
