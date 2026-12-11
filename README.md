# Antigravity Manager (AGM)

**Antigravity için yerel çoklu hesap ve kota yöneticisi.** Rust çekirdeği, [Rune](https://github.com/anomalyco/rune) GPU masaüstü arayüzü ve `agm` komut satırı aracı.

Hesapların OAuth token’ları işletim sisteminin güvenli kasasında (Windows Credential Manager, macOS Keychain, Linux Secret Service) saklanır; harici yerel HTTP sunucusu açılmaz.

## Kurulum (Windows)

[GitHub Releases](https://github.com/Nuilas/AGM/releases/latest) sayfasından **`Antigravity-Manager-Setup-x64.exe`** kurulum dosyasını indirip çalıştırın.

Kurulum sihirbazı:
- Yönetici izni gerektirmeden `%LOCALAPPDATA%\Programs\Antigravity Manager` klasörüne `agm-desktop.exe` ve `agm.exe` dosyalarını kurar.
- **Microsoft Visual C++ 2015–2022 Redistributable (x64)** eksikse kurulum sırasında resmi Microsoft sunucusundan indirip kurmayı teklif eder (veya resmi indirme sayfasını açar).
- **Antigravity / `agy` CLI** algılanmazsa resmi indirme sayfasına yönlendirir.
- İsteğe bağlı olarak `agm` CLI komutunu kullanıcı `PATH` değişkenine, Başlat Menüsü kısayolunu ve Windows başlangıç kaydını ekler.

## Özellikler

- **Çoklu hesap yönetimi:** Birden fazla Google hesabını ayrı OS kasa kayıtlarında saklama, canlı hesabı yakalama, Google OAuth ile yeni hesap ekleme ve tek tıkla hesap değiştirme.
- **Gerçek kota takibi:** `agy` üzerinden 5 saatlik ve haftalık kalan kota yüzdeleri, yatay durum çubukları, sıfırlanmaya kalan süre ve abonelik planı (`Ultra`, `Pro`, `Plus`, `Free`) öncelik sıralaması.
- **Gizlilik modu:** Üst çubuktaki göz düğmesiyle hesap adlarını anlık maskeleme (`exa***ame`).
- **Şifreli yedekleme ve aktarım:** Tüm hesapları parola ile şifreli tek pakete dışa aktarıp başka bir bilgisayarda içe aktarma.
- **Düşük kaynak kullanımı:** Sistem tepsisi flyout tasarımı; pencere kapandığında GPU cihazı, swapchain ve atlas serbest bırakılır, Windows çalışma kümesi kırpılır.
- **Tek tıkla güncelleme:** **Ayarlar → Güncelleme denetle** veya `agm update` komutu ile GitHub Releases üzerinden SHA-256 doğrulamalı otomatik yükseltme.

## CLI Kullanımı (`agm`)

```powershell
# Canlı Antigravity hesabını kaydet
agm init

# Hesap ve kota durumunu görüntüle
agm status
agm accounts list

# Hesaplar arası geçiş yap
agm use <hesap_adi> --restart

# Şifreli yedek dışa / içe aktar
agm accounts export backup.agm
agm accounts import backup.agm

# GitHub Releases üzerinden güncelleme denetle / kur
agm update --check
agm update

# Masaüstü arayüzünü aç
agm ui
```

## Kaynaktan Derleme

Rust **1.99.1** (`rust-toolchain.toml`) gereklidir:

```powershell
cargo build --locked --release --workspace
```

Derleme çıktıları:
- `target/release/agm-desktop.exe` (masaüstü uygulaması)
- `target/release/agm.exe` (CLI)

Windows kurulum paketini (`.exe`) ve `SHA256SUMS.txt` dosyasını yerelde üretmek için (Inno Setup 6 gerektirir):

```powershell
.\installer\build-installer.ps1
```

## Lisans

[MIT](LICENSE)
