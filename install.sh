#!/usr/bin/env bash
set -euo pipefail

if ! command -v cargo >/dev/null 2>&1; then
  echo "Hata: cargo bulunamadi. Once rustup kurun." >&2
  exit 1
fi

echo "[1/4] Tum moduler release ikilileri derleniyor..."
cargo build --release --workspace

echo "[2/4] /usr/local/bin altina kuruluyor..."
for bin in latch latchctl latch-lock latch-watchdog latch-editor; do
  sudo install -Dm755 "target/release/$bin" "/usr/local/bin/$bin"
done

echo "[3/4] PAM profili kontrol ediliyor (/etc/pam.d/latch)..."
if [ ! -f /etc/pam.d/latch ]; then
  echo '@include common-auth' | sudo tee /etc/pam.d/latch >/dev/null
  echo "Olusturuldu: /etc/pam.d/latch"
else
  echo "Mevcut /etc/pam.d/latch korundu."
fi

echo "[4/4] Masaustu baslatici ve varsayilan ayar hazirlaniyor..."
mkdir -p "$HOME/.local/share/applications"
cat << 'DESKTOP' > "$HOME/.local/share/applications/latch-editor.desktop"
[Desktop Entry]
Name=Latch Editör
Comment=Latch kilit ekranı tema ve zamanlayıcı düzenleyicisi
Exec=/usr/local/bin/latch-editor
Icon=preferences-desktop-screensaver
Terminal=false
Type=Application
Categories=Settings;Utility;
DESKTOP

CFG_PATH="${XDG_CONFIG_HOME:-$HOME/.config}/latch/config.toml"
if [ ! -f "$CFG_PATH" ]; then
  /usr/local/bin/latch init-config -o "$CFG_PATH"
fi

echo ""
echo "Kurulum tamamlandi (v0.5.0 moduler omurga):"
echo "  latch, latchctl, latch-lock, latch-watchdog, latch-editor"
