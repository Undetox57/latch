#!/usr/bin/env bash
set -euo pipefail

pkill -f "latch daemon" || true
sudo rm -f /usr/local/bin/latch
rm -f "$HOME/.local/share/applications/latch-editor.desktop"

echo "Latch kaldirildi."
echo "Kullanici ayarlari ve PAM profili korundu:"
echo "  ${XDG_CONFIG_HOME:-$HOME/.config}/latch"
echo "  /etc/pam.d/latch"
