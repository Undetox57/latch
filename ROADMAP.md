# Latch — v1.0 Tam Yol Haritası (75 Madde)

> Hedef: Sıfır limit özelleştirme, sıfır maliyetli modülerlik, patates PC dostu performans.
> Durum işaretleri: `[x]` tamamlandı · `[ ]` planlı (kısmi temeli atılanlar parantezle belirtilmiştir).

## Mimari Omurga (6 Crate)
- [x] `latch-core` (yapılandırma, PAM, ön-test, kurtarma, denetim günlüğü)
- [x] `latch-platform` (Linux/Wayland/Niri soyutlama katmanı)
- [x] `latch-lock` (bağımsız düşük RAM kilit ikilisi)
- [x] `latch-watchdog` (gözetmen süreç ve K1/K4 kurtarma kalkanı)
- [x] `latch-editor` (bağımsız 3 vitesli editör ikilisi)
- [x] `latchctl` (CLI yönetim ve Niri entegrasyon aracı)

---

## K — Çelik Çekirdek, Güvenlik ve Kurtarma (K1–K7)
- [x] **K1** — Değiştirilemez Çelik Çekirdek (GPU/tema bağımsız yedek giriş ekranı)
- [x] **K2** — Kör Kimlik Doğrulama (parola belleği `zeroize` ile temizlenir, tema katmanına sızmaz)
- [x] **K3** — İzin Kalkanı (indirilen tema/eklenti sandbox'ı)
- [x] **K4** — Çökme Döngüsü Kırıcı (tekrarlayan hatada otomatik güvenli mod)
- [x] **K5** — Çevrimdışı Acil Kurtarma Kodları (tek kullanımlık, tuzlanmış hash'li kodlar)
- [ ] **K6** — Bildirim ve Pencere Sızıntısı Kalkanı (yalnızca özet sayaç)
- [x] **K7** — Temiz Kilit Katmanı (`ext-session-lock-v1` güvenli oturum kilidi)

## G — Görünüş, Ses ve Deneyim (G1–G11)
- [ ] **G1** — Derinlik Maskesi (saat/widget'ları duvar kağıdı ön planının arkasına alma)
- [ ] **G2** — Görünmez Giriş Yöntemleri (duvar kağıdında gizli tıklama noktaları, gizli kısayollar)
- [x] **G3** — Duruma Tepki Veren Efektler (VHS, CRT, renk sapması, blur, hata glitch'i)
- [x] **G4** — Açılış / Geçiş Animasyonları
- [ ] **G5** — İşitsel Özelleştirme (mekanik klavye, kasa kadranı, retro hata sesleri)
- [ ] **G6** — Kamufle Modu (sahte Windows güncellemesi, sahte terminal, arıza ekranı)
- [ ] **G7** — Mekanik / İnteraktif Kilit Widget'ları (çelik kasa kadranı, piyano tuşları, desen, ritim)
- [x] **G8** — Koşula Göre Tema Geçişi (saat, pil, ağ durumuna göre otomatik geçiş)
- [x] **G9** — Profil Tabanlı Tema Geçişi (ev, ofis, gece, oyun)
- [ ] **G10** — Masa Saati / Ambient Modu
- [x] **G11** — Prosedürel Canlı Arka Planlar

## D — Donanım, Performans ve Fiziksel Dünya (D1–D7)
- [ ] **D1** — Patates PC Performans Radarı (canlı RAM/CPU/GPU bütçesi)
- [x] **D2** — Akıllı Uyku / Dinamik FPS Düşürme
- [ ] **D3** — Çoklu Monitör Seçenekleri (ana/yan ekran ayrı görünüm ve karartma)
- [ ] **D4** — Fiziksel Anahtar (USB) ile Kilit Açma / Kilitleme
- [ ] **D5** — Oyun Kolu (Gamepad) ile Kilit Açma
- [ ] **D6** — Yerel Ağ / Telefon ile Kilit Açma (tek kullanımlık QR / LAN)
- [ ] **D7** — Donanım / Seri Port (COM) Köprüsü (RFID, NFC, parmak izi, fiziksel anahtar)

## S — Güvenlik Etkileşimi, Savunma ve Sosyal Katman (S1–S5)
- [ ] **S1** — Canlı Gözetleme Penceresi
- [x] **S2** — Yem / Panik PIN (Duress PIN)
- [x] **S3** — Özelleştirilebilir Yanlış Deneme Cezası (özel limit, katlanan bekleme süresi, `on_auth_fail` / `on_lockout` kancaları)
- [ ] **S4** — "Kapıya Not Bırak" (tek yönlü Post-it widget'ı)
- [ ] **S5** — Yakınlık / Cihaz Tabanlı (Bluetooth) Otomatik Kilitleme

## E — Editörün Derin Güçleri (E1–E8)
- [x] **E1** — Canlı Önizleme (gerçek kilit çizim motoruyla anlık önizleme)
- [x] **E2** — Hatalı Giriş / Güvenlik Olay Günlüğü (`audit.log` ve `latch log`)
- [x] **E3** — Geri Alma (Undo / Redo)
- [ ] **E4** — Her Şeyi Her Şeye Bağlama (Data Binding)
- [ ] **E5** — Görsel Düğüm (Node) Mantık Editörü
- [ ] **E6** — Çözünürlük Bağımsız Akıllı Çapalama (Responsive Anchors)
- [ ] **E7** — Editör İçi "Patates PC Simülatörü"
- [ ] **E8** — Taslak / İstek Modu (Blueprint)

## P — Arka Plan Servisleri ve Otomasyon (P1–P4)
- [ ] **P1** — Canlı Servis Anahtarları (Tailscale / VPN / yerel servis LED kontrolü)
- [x] **P2** — Kilit / Açılış Olay Tetikleyicileri (yaşam döngüsü kancaları)
- [ ] **P3** — Beyaz Listeli Mini Komut Paleti
- [ ] **P4** — Oturum Öncesi Başlatıcı Köprüsü

## UX — Editör UX ve "Aşamalı Derinlik" (UX1–UX15)
- [ ] **UX1** — İçini Aç / Parçala (Deconstruct)
- [ ] **UX2** — Canlı Olay Simülatörü *(temel 6 mod v0.4.0'da; genişletilecek)*
- [ ] **UX3** — Çift Yönlü Senkronizasyon (görsel editör ↔ yapılandırma dosyası)
- [ ] **UX4** — Widget Paketleme
- [ ] **UX5** — Röntgen Görünümü (X-Ray)
- [ ] **UX6** — Remix Başlangıcı
- [x] **UX7** — Akıllı Test Modu / Dry-Run (zorunlu PAM ön-test kapısı ve grafiksel modal)
- [ ] **UX8** — Taslak / İstek Modu UX'i
- [ ] **UX9** — Özelleştirilebilir Editör Kimliği *(temel Soft-Edge uyumu v0.3.0'da; genişletilecek)*
- [ ] **UX10** — Otomatik Renk Paleti (duvar kağıdından palet çıkarma)
- [ ] **UX11** — Mıknatıslı Hizalama (Snapping)
- [ ] **UX12** — Klavye Komut Paleti
- [ ] **UX13** — Karşılaştırma Perdesi
- [ ] **UX14** — Çoklu Ekran Sekmeleri
- [ ] **UX15** — Çok Modlu Çalışma Alanı (Stüdyo → Tasarımcı → Atölye)

## F — `.latch` Formatı, Paketleme ve Ekosistem (F1–F6)
- [x] **F1** — Tek Dosya ve Şeffaf İçerik (`.latch` arşivi)
- [x] **F2** — Parçalı Paylaşım (Mikro Paketler)
- [x] **F3** — İhtiyaç Bildirimi ve Geleceğe Dayanıklılık (Manifest)
- [x] **F4** — Dışa Aktarma Sırasında Otomatik Patates PC Diyeti
- [x] **F5** — Kendi Widget'ını Paketle (Prefab Sistemi)
- [x] **F6** — Sıfır Bulut ve Tam Özgür Paylaşım

## L — Linux, Wayland ve Niri Entegrasyonu (L1–L5)
- [ ] **L1** — Kademeli Grafik Motoru (Vulkan → OpenGL ES → CPU `tiny-skia`)
- [ ] **L2** — Sıfır Yüklü Sistem Veri Köprüsü (D-Bus / Niri IPC)
- [ ] **L3** — `greetd` Entegrasyonu
- [ ] **L4** — `latchctl` & Niri Entegrasyonu
- [x] **L5** — Ekran Tak-Çıkar (Hotplug) Güvenlik Zırhı

## T — Teknik Altyapı Zırhları (T1–T4)
- [x] **T1** — İzole Doğrulama Süreci (PAM + Latch Vault hibrit kasa)
- [x] **T2** — Derleme Zamanı Modül Diyeti (Cargo feature flag'leri)
- [ ] **T3** — Başlangıç Gecikmesini Yok Eden Önbellek
- [ ] **T4** — Canlı Teşhis Aracı

## M — Tema Zekâsı ve Veri Modeli (M1–M4)
- [x] **M1** — Kullanıcı Değişkenleri
- [x] **M2** — Widget Durum Makinesi (State Machine)
- [x] **M3** — Otomatik Sürüm Göçü (`schema_version` ve ileriye dönük göç katmanı)
- [x] **M4** — Gömülü Simülasyon Profilleri
