# all-in-one

**Antigravity hesap ve kota merkezi. Rust çekirdeği, [Rune](https://github.com/anomalyco/rune) yerel masaüstü arayüzü ve CLI.**

Windows, macOS ve Linux için yeniden yazılmıştır. Profillerin OAuth token’ları işletim sisteminin güvenli kasasında saklanır. Arayüz HTML/WebView değildir; Rune ile GPU üzerinde çizilir. Yerel HTTP yönetim sunucusu açılmaz.

> Rust sürümü **0.5.9** geliştirme sürümüdür. Python **0.4.1** kodu `aio/` ve `tests/` altında geçiş referansı olarak korunur; Rust uygulamasının çalışması için Python gerekmez. Diğer işletim sistemlerinde gerçek Antigravity oturumuyla doğrulama ayrı bir entegrasyon adımıdır; CI’daki derleme testleri bunun yerine geçmez.

## Özellikler

- Birden fazla Google hesabını ayrı profil kasalarında tutma.
- Canlı hesabı yakalama, OAuth ile yeni hesap ekleme, yeniden adlandırma, ana hesap koruması.
- Antigravity’yi kontrollü kapatıp doğrulanmış hesaba geçme; hata durumunda geri alma.
- `language_server` üzerinden gerçek, **model bazlı** kota ve yenilenme zamanı.
- High/Medium/Low varyantlarını arayüzde tek model ve ortak kota satırında gösterme; farklı modelleri yalnız kota yüzdeleri aynı diye birleştirmeme.
- Bilinmeyen kotayı `null` olarak koruma; ham model kimliklerini ve JSON/CLI verilerini değiştirmeme.
- Plan, prompt/flow kredileri, önbellek ve düşük kota uyarıları.
- Hesap araması, filtreler, sıralama, sistem/açık/koyu görünüm.
- Sol rayı yalnız Antigravity hesaplarına ayıran, seçili hesabı tek odakta gösteren sade cam arayüz; Windows 11’de DWM Acrylic zemini yarı opak kabuk altında görünür kalır.
- Arka plan yenilemesi; ağ ve keyring işlemleri arayüz thread’inde çalışmaz.
- Windows’ta çarpıyla sistem tepsisine gizleme; tepsi menüsünden pencereyi gösterme ve güvenli çıkış.
- Test ve ekran görüntüsü için **gerçek hesaplara erişmeyen demo modu**.

## Kurulum ve derleme

[Rustup](https://rustup.rs/) ve platformunuzun yerel derleme araçları gereklidir. `rust-toolchain.toml`, Rune ile uyumlu **Rust 1.99.1** sürümünü seçer. Rune ve rune-kit aynı commit’e sabitlenmiştir; `Cargo.lock` depoya dahildir.

### Windows

Derlemek için Visual Studio Build Tools: **Desktop development with C++**, MSVC x64/x86 araçları ve Windows SDK. Hazır Windows x64 ikilileri için **Microsoft Visual C++ 2015–2022 Redistributable (x64)** gerekir; `VCRUNTIME140.dll` bulunamıyorsa Microsoft’un resmî runtime paketini yükleyin. Rune arayüzü için uyumlu grafik sürücüsü gerekir. İşletim sistemi kasası Windows Credential Manager’dır; `secret-tool` gerekmez.

0.5.2, mevcut kullanıcıya zaten tam erişim verilmiş `Administrators` sahipli AIO dosyalarını güvenli biçimde kullanıcı sahipliğine alır. Başka kullanıcı sahipliği ve bağlantı korumaları korunur. Başlangıç başarısız olursa gerçek dosya hatası gösterilir; **Hizmeti yeniden dene** işçiyi yeniden oluşturur. [Windows başlangıç düzeltmesi](docs/STARTUP-RECOVERY.md).

### macOS

Xcode Command Line Tools. Token kasası macOS Keychain’dir. Uygulama varsayılan ve kullanıcı Applications dizinlerinde keşfedilir.

### Linux

C/C++ derleyicisi, `pkg-config`, Wayland/X11 ve xkbcommon geliştirme kütüphaneleri gerekir. Örneğin Debian/Ubuntu:

```bash
sudo apt install build-essential pkg-config libxkbcommon-dev libwayland-dev libx11-xcb-dev libvulkan-dev libfontconfig1-dev libsecret-tools libnotify-bin
```

Çalışma anında açık bir Secret Service oturumu (GNOME Keyring / KDE Wallet), `secret-tool` ve GPU sürücüsü gerekir. `notify-send` masaüstü bildirimleri içindir.

### Ortak komutlar

```bash
cargo build --locked --release --workspace
```

Masaüstü arayüzü:

```bash
cargo run --locked --release -p aio-desktop
```

Demo görünümü; gerçek keyring ve hesaplara erişmez:

```bash
cargo run --locked --release -p aio-desktop -- --demo
```

CLI:

```bash
cargo run --locked --release -p aio-cli -- --help
```

Derleme çıktısı `target/release/aio` ve `target/release/aio-desktop` dosyalarıdır; Windows’ta `.exe` uzantılıdır. İkisini aynı dizine yerleştirdiğinizde `aio ui` Rune uygulamasını açar. Depo içinden `./bin/aio` (Linux/macOS/Git Bash) veya `bin/aio.ps1` (PowerShell) Rust derlemesini seçer; sessizce eski Python sürümüne dönmez. Eski `aio ui --port ...` ve `--no-browser` seçenekleri yoktur; artık web sunucusu çalışmaz.

## İlk hesap ve geçiş

Antigravity’de kendi Google hesabınızla giriş yaptıktan sonra:

```bash
aio init
```

Bu işlem mevcut token’ı `main` profiline kaydeder, canlı hesabı değiştirmez.

```bash
aio accounts capture work --label "İş hesabı"
```

```bash
aio use work --restart
```

`--restart` Antigravity’yi kapatır, hedef hesabı doğrular ve yeniden açar. Kaydedilmemiş çalışmalarınızı önce kaydedin. `--force` yalnızca açıkça istediğinizde zorla sonlandırmayı etkinleştirir. `--no-validate` doğrulamayı atlar; normal kullanımda önerilmez.

Ana ve aktif profil silinmeye karşı korunur. Hesap geçişi MCP, skills, projeler ve konuşmaları değiştirmez; yalnız canlı OS kimlik kaydı ve `app_storage.json` içindeki son giriş etiketi güncellenir.

0.5.5’te geçiş, yeni Google OAuth girişi başlatmaz. Kayıtlı token önce Antigravity’nin `StoredToken` biçimine hazırlanır; Windows yazımı her zaman BOM’suz UTF-8 olur. Hedef hesap, izole language_server’da **GetAuthStatus → GetUserStatus** sırasıyla doğrulanır; yalnız kota yanıtı artık oturum başarısı sayılmaz. Oturum kabul edilmezse eski kayıt geri yüklenir ve uygulama giriş ekranına yönlendirilerek açılmaz. [Hesap geçişi ve uyumluluk düzeltmesi](docs/ACCOUNT-SWITCH.md).

0.5.6, kasada duran access token’ın tarihi geçmiş olduğu hâlde oturumun çalıştığı durumda gösterilen yanlış “yenileme gerekiyor” uyarısını düzeltir. Refresh anahtarı olan kayıtta Antigravity token’ı kendisi yenilediği için uyarı gösterilmez; yalnız refresh anahtarı yoksa yeniden giriş istenir. Oturum doğrulaması yine `GetAuthStatus` sonucuna dayanır.

## Yeni Google hesabı ekleme

Arayüzde **+ Hesap ekle → Google ile hesap ekle** düğmesine basın. Sistem tarayıcısında hesabınızı seçip Google iznini onaylayın. **İstemci dosyası hazırlamak, client_id/client_secret girmek veya Google Cloud projesi kurmak gerekmez.**

CLI’de aynı akış:

```bash
aio login
```

Yerleşik Antigravity masaüstü istemcisi, PKCE S256 ve rastgele `state` kullanılır; callback yalnız loopback adresinde dinler. Token yalnız profilin OS kasasına yazılır; mevcut canlı hesap değiştirilmez. Giriş ekranında tarayıcıyı tekrar açma ve **Girişi iptal et** bulunur. İptal yalnız o denemeyi durdurur; yeniden giriş için uygulamayı kapatıp açmanız gerekmez.

Gelişmiş kullanıcıların özel istemci ayarı için `oauth-client.local.json` desteği isteğe bağlı olarak korunur. Normal kullanımda dosya oluşturulmaz ve gerekmez. [OAuth akışı, public istemci kaydı ve güvenlik sınırları](docs/OAUTH.md).

## Komutlar

| Komut | İşlev |
|---|---|
| `aio init` | Canlı hesabı ana profil olarak alır. |
| `aio status --json` | Token içermeyen durum özeti. |
| `aio accounts list` | Kayıtlı hesaplar. |
| `aio login` / `aio accounts login` | Google OAuth ile hesap ekleme. |
| `aio accounts capture <ad>` | Canlı hesabı kaydetme. |
| `aio accounts capture <ad> --overwrite` | Kayıtlı token’ı yenileme. |
| `aio use <ad> --restart` | Kapatma, doğrulama ve yeniden açmayla geçiş. |
| `aio use <ad> --stop --no-launch` | Geçiş sonrası uygulamayı kapalı bırakma. |
| `aio accounts rename <eski> <yeni>` | Profil adını değiştirme. |
| `aio accounts primary <ad>` | Ana hesabı değiştirme. |
| `aio accounts delete <ad> [--yes]` | Korumalı olmayan profili silme. |
| `aio quota [ad] [--refresh] [--all] [--json]` | Kota önbelleği ve canlı okuma. |
| `aio ui [--demo]` | Rune masaüstü uygulaması. |
| `aio watch [--all] [--once] [--no-notify]` | Kota izleme ve bildirimler. |
| `aio app status/start/stop` | Antigravity süreç kontrolü. |
| `aio app stop --force` | Kapanmayan süreçleri zorla sonlandırma. |
| `aio doctor [--probe] [--json]` | Ortam ve isteğe bağlı canlı RPC denetimi. |

Toplu kota okuması için Antigravity kapalı olmalıdır. Aktif hesabın kotası çalışan uygulamadan okunabilir. Başka hesaba ait kota izole geçici HOME/USERPROFILE ile başlatılan language_server’dan alınır. Her geçici keyring değişimi sonrası önceki kayıt geri yüklenir; geri yükleme hatası gizlenmez.

Pencere kapalıyken aynı `Antigravity.exe` dosyasını kullanan, Node modu kesin doğrulanmış yardımcılar IDE açık sayılmaz ve sonlandırılmaz. Yalnız `--import` bayrağı veya pencere bulunmaması muafiyet sağlamaz; gerçek IDE/LS ve belirsiz süreç koruması korunur. Kapanış tamamlanmazsa hata mesajı kalan PID’leri gösterir. [Süreç ayrımı ve kapanış](docs/PROCESS-RECOVERY.md).

### Güvenli iptal ve kapanış

Windows’ta pencere çarpısı uygulamayı kapatmak yerine sistem tepsisine gizler; arka plan yenilemesi ve devam eden işlemler sürer. Tepsi simgesine sağ tıklayıp **Göster** ile pencereyi geri açın veya **Çıkış** ile uygulamayı tamamen kapatın. Simgeye birincil tıklama da pencereyi geri açar. Tepsi oluşturulamazsa normal kapatma korunur; Linux/macOS’ta bu özellik etkin değildir. [Tepsi davranışı ve doğrulama](docs/SYSTEM-TRAY.md).

Windows 11’de pencere, belgelenmiş DWM Acrylic sistem malzemesini kullanır; işletim sistemi bu malzemenin altında masaüstü duvar kağıdı katmanını bulanıklaştırır, arayüz kendi içinde sahte blur üretmez. Kabuk yalnız yarım opaklık taşır (koyu 0,45 / açık 0,55), böylece bulanık zemin tasarımın parçası olarak görünür; metin ve kontroller opaktır. Uzak oturum, yüksek karşıtlık, kapalı saydamlık efektleri veya DWM hatasında arayüz okunabilir opak yüzeye döner. Saydamlığı kapatmak için `AIO_MATERIAL=off` ayarlayın. [Arayüz tasarımı](docs/UI-DESIGN.md).

CLI’de `Ctrl+C` (Unix’te ayrıca `SIGTERM`/`SIGHUP`) yeni işi durdurur; devam eden sınırlı süreli backend çağrısı ve oturum geri yüklemesi tamamlanmadan süreç çıkmaz. Masaüstü uygulamasından gerçek çıkışta da aynı iptal işareti verilir ve işçi beklenir. Toplu tarama sonraki hesaba geçmez; iptal sonucu başarılı kota önbelleğini bozmaz. OAuth callback dinleyicisi kapanır ve iptalden sonra dönen token profil olarak kaydedilmez.

İptal anında henüz kalıcılaştırılmamış geçiş geri alınır. Kısa atomik işlem zaten kalıcılaştırıldıysa tamamlanmış değişiklik korunur, yeni bir yeniden başlatma yapılmaz. Geri yükleme başarısızlığı iptal mesajından önceliklidir. Ağ/OS çağrısının zaman aşımı nedeniyle kapanış hemen olmayabilir. **Görev Yöneticisi ile zorla öldürme, `SIGKILL`, sistem çökmesi veya elektrik kesintisi için tam crash-recovery garantisi yoktur**; bu durumlarda geçici keyring hesabı kalabilir. Kritik işlem sırasında zorla sonlandırmayın.

## Veri ve platform uyumluluğu

Varsayılan veri dizini tüm platformlarda `~/.all-in-one`; `AIO_HOME` ile değiştirilebilir. Linux’taki önceki Python verileri yerinde okunabilir:

| Veri | Biçim |
|---|---|
| `state.antigravity.json` | Python uyumlu state v1; profil metadatası ve ayarlar. |
| `quota_cache/antigravity/<ad>.json` | Kota önbelleği v2; token içermez. |
| `alerts.antigravity.json` | Uyarı tekrarını önleyen kayıtlar. |
| `keyring.lock` | Süreçler arası kilit; token içermez. |
| `oauth-client.local.json` | Yerel OAuth istemci bilgileri. |

OS kasaları birbirine taşınmaz. Linux’taki profil metadatasını Windows’a kopyalamak Windows kasasına token aktarmaz; yeni platformda kendi hesabınızı yakalayın veya OAuth ile ekleyin. Gerçek uygulama kurulumunuzdaki kimlik kaydı beklenen biçimde değilse uygulama tahmin ederek üzerine yazmak yerine hata verir.

Standart dışı Antigravity kurulumlarında:

- `AIO_ANTIGRAVITY_BINARY`: uygulamanın çalıştırılabilir dosyası.
- `AIO_LANGUAGE_SERVER_BINARY`: language_server çalıştırılabilir dosyası.
- `AIO_ANTIGRAVITY_USER_DATA`: Antigravity kullanıcı verisi dizini.
- `AIO_GEMINI_DIR`: Gemini veri dizini.
- `AIO_DESKTOP_BINARY`: CLI’nin açacağı Rune uygulamasının yolu.

## Güvenlik

- Token’lar OS kasasında; uygulama state/cache çıktısına yazılmaz.
- Sırların `Debug` çıktısı maskelenir ve `Secret` belleği bırakılırken temizlenir.
- Google isteklerinde TLS doğrulaması açıktır; access token URL’ye eklenmez.
- Self-signed TLS istisnası yalnız doğrulanmış sayısal loopback language_server bağlantısı içindir.
- Komutlar shell üzerinden oluşturulmaz; OAuth access/refresh token’ları komut satırına konmaz. Antigravity protokolünün yerel CSRF nonce’u LS argümanında bulunur; paylaşımlı makinelerde süreç listesi görünürlüğü dikkate alınmalıdır.
- Unix’te özel dosyalar 0600, dizinler 0700; Windows’ta kullanıcı DACL koruması.
- Tüm yazıcılar aynı süreçler arası kilidi kullanır. Bozuk durum dosyası sessizce boş state’e çevrilmez.
- Yerel Rune arayüzünde HTML/JavaScript yorumlanmaz; eski DOM enjeksiyonu yolu ve yönetim API’sinin CSRF yüzeyi yoktur.

Eski Python kodu bu yeni güvenlik modelini kendiliğinden kazanmaz; geriye dönük referans olarak korunmaktadır.

## Geliştirme ve test

```bash
cargo fmt --all --check
```

```bash
cargo clippy --locked --workspace --all-targets -- -D warnings
```

```bash
cargo test --locked --workspace
```

Rune headless ekran görüntüsü ve erişilebilirlik ağacı; gerçek hesap kullanılmaz:

```bash
cargo run --locked -p aio-desktop -- --scene dashboard --snap dashboard.png --tree dashboard.json
```

Sahneler: `dashboard`, `overview`, `empty`, `settings`, `error`. `--size 640x820` ve `--theme light` gibi Rune tooling seçenekleri desteklenir. Ekran görüntüleri için çalışan bir grafik bağdaştırıcısı gerekebilir; Runtime etkileşim testleri GPU olmadan çalışır.

`.github/workflows/rust.yml`, Windows/macOS/Linux üzerinde format, Clippy, test ve CLI denetimlerini tanımlar. GPU’suz Rune Runtime testleri üç hedefte de çalışır; Rune `--tree` de grafik aygıtı başlattığından ek ağaç smoke testi yalnız Linux’ta Mesa Vulkan yazılım bağdaştırıcısıyla yapılandırılmıştır. Yerel olarak yapılan kontroller CI’ın gerçekten çalıştığı anlamına gelmez.

## Mimari

| Paket | Sorumluluk |
|---|---|
| `aio-core` | Veri, hesap işlemleri, kota ayrıştırma, kilitler, uyarılar ve platform entegrasyonları. |
| `aio-cli` | clap komutları; ikili adı `aio`. |
| `aio-desktop` | Rune + rune-kit yerel arayüz, iş kuyruğu ve demo sahneleri. |

[Geçiş planı ve mimari](docs/RUST-MIGRATION.md) · [Arayüz kararları](docs/UI-DESIGN.md) · [Doğrulama raporu ve sınırlar](docs/VALIDATION.md)

## Sınırlamalar

Antigravity’nin özel RPC şeması veya kimlik saklama biçimi Google tarafından değiştirilebilir. Gerçek OAuth için uyumlu bir OAuth istemcisi ve kullanıcı etkileşimi gerekir. Birden fazla hesabın kotasını okumak tek canlı keyring kaydını sırayla kullanır; eşzamanlı kullanım sınırlaması devam eder. Windows toast bildirimleri taşınabilir sürümde Windows PowerShell uygulama kimliğiyle gösterilir; özel uygulama kimliği kurulumu yoktur. Aynı OS keyring kaydını kullanan süreçlerde aynı AIO_HOME kullanılmalıdır; farklı veri dizinleriyle eşzamanlı keyring işlemi desteklenmez. İmzalı kurulum paketi, kod imzalama ve otomatik güncelleme bu kaynak sürümüne dahil değildir.

## Lisans

[MIT](LICENSE). Rune ve bağımlılıkları kendi lisanslarına tabidir. Hesapları yalnız yetkili olduğunuz şekilde, Antigravity ve Google kullanım koşullarına uygun kullanın.
