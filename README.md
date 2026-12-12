# Latch

Debian + Niri (Wayland) için Rust ile geliştirilmiş hafif, **Soft-Edge** tasarımlı ekran kilidi ve boşta kalma yöneticisi.

## Özellikler

- `ext-session-lock-v1` protokolü ve CPU tabanlı `tiny-skia` çizimi
- Sistem PAM (`libpam`) doğrulaması ve `zeroize` ile parola belleği temizliği
- Yapılandırma parmak izine (FNV-1a) bağlı zorunlu ön-test (`latch test`) kapısı
- Duvar kağıdı ölçekleme/karartma önbelleği ve Türkçe saat/tarih görünümü
- `ext-idle-notify-v1` + `systemd-logind` uyku geciktirme kilidi (`latch daemon`)

## Kurulum

~~~bash
cargo build --release -p latch
sudo install -m 755 target/release/latch /usr/local/bin/latch
echo '@include common-auth' | sudo tee /etc/pam.d/latch
~~~

## Kullanım

~~~bash
latch init-config -o ~/.config/latch/config.toml
latch validate
latch test
latch status
latch lock
latch daemon
~~~

Geliştirme sırasında güvenli test için:

~~~bash
latch lock --dev-timeout 30
~~~

## Niri Entegrasyonu (`~/.config/niri/config.kdl`)

~~~kdl
spawn-at-startup "latch" "daemon"
Super+Alt+L allow-when-locked=false { spawn "latch" "lock"; }
~~~
