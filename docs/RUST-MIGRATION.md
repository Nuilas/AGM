# Rust + Rune geçiş planı

## Bağlam

0.4.1 sürümü Linux, Secret Service, `flock` ve POSIX süreç gruplarına bağlı. Amaç aynı hesap/kota davranışlarını Windows, macOS ve Linux üzerinde çalışan Rust çekirdeğine taşımak ve HTML/FastAPI arayüzünü anomalyco/rune ile yerel GPU masaüstü arayüzüyle değiştirmek. Python sürümü geçiş süresince korunur; yeni sürüm Python veya yerel bir HTTP API gerektirmez.

## Uygulanan yapı

- `crates/aio-core`: ortak veri modelleri, Python state v1 / kota cache v2 uyumluluğu, atomik depolama, profil geçişi, geri alma, uyarılar, kotanın model bazlı ayrıştırılması.
- `crates/aio-core/src/platform`: işletim sistemi yolları, Secret Service / Keychain / Windows Credential Manager, süreç keşfi ve güvenli kapatma, izole language_server probe, Google OAuth callback.
- `crates/aio-cli`: clap tabanlı `aio` komutları; mevcut hesap, kota, watch, doctor komutlarının korunması. `aio ui` yerel Rune uygulamasını açar.
- `crates/aio-desktop`: Rune ve rune-kit; hesap listesi + seçili hesap modeli ayrıntıları, canlı oturum, arama/filtre/sıralama, onay pencereleri, OAuth ekleme, ayarlar/tema. Ağ ve keyring işlemleri UI thread’inden ayrı bir iş kuyruğunda yürür.

Rune sürümü `3ff3cc6152b9034a1d996e3a5575c51fab3b56b8` commit’ine sabitlenir; upstream’in Rust 1.99.1 araç zinciri kullanılır. macOS/Linux desteği yalnızca yol koşullarıyla değil hedefe özgü derleme/test matrisiyle kontrol edilir.

## Güvenlik ve uyumluluk

- Token yalnızca OS kasasında; Secret tipinde `Debug` maskesi ve drop sırasında zeroize. Snapshot/JSON/diagnostic çıktılarında token yok.
- Canlı OS kimlik kaydının kesin adlandırması korunur; desteklenmeyen kayıt biçimi tahmin edilip üzerine yazılmaz. Windows eski UTF-16/BOM kayıtlarını okuyabilir, ancak yazım Antigravity’nin Go okuyucusu için daima BOM’suz UTF-8’dir. Düz OAuth profilleri aktarımda `StoredToken.token` altında hazırlanır; mevcut nested kaydın ham JSON’u ve geri alma kaydı korunur.
- Normal hesap geçişi yeni OAuth girişi çağırmaz. Yeniden açmadan önce izole LS ile `GetAuthStatus.hasValidAuth` ve `GetUserStatus.email` birlikte doğrulanır; kota başarısı oturum kabulü yerine kullanılmaz. [Geçiş sözleşmesi](ACCOUNT-SWITCH.md).
- Tüm state değişiklikleri ve keyring geçişleri aynı süreçler arası kilitle korunur. Başarısız geçiş eski token ve app_storage içeriğine döner; başarısız geri alma açık hata olarak raporlanır.
- CLI sinyali ve masaüstü uygulamasından gerçek çıkış ortak cooperative cancellation kullanır. Sistem tepsisine gizlemek işçiyi veya devam eden işlemi iptal etmez. Devam eden geçici keyring değişimi geri alınır, kalan hesaplar taranmaz; UI olay kuyruğu join’den önce kapatılır. İptal edilmiş OAuth sonucu kaydedilmez. Normal tamamlanmış işlem geri alınmaz; SIGKILL/elektrik kesintisi için crash journal garantisi yoktur.
- OAuth PKCE S256 + rastgele state, loopback callback, kesin callback yolu, zaman aşımı, tek kullanımlık code. Yerleşik public masaüstü istemcisiyle ek yapılandırma gerekmez; özel istemci dosyası yalnız isteğe bağlıdır. Girişe özel iptal ve tekrar deneme native UI’den yapılır. Token URL query’sinde taşınmaz; Google isteklerinde TLS doğrulaması açıktır. Kayıt kaynağı ve public client sınırı [OAUTH.md](OAUTH.md) içinde açıklanır.
- Harici komutlarda shell kullanımı yok; token komut satırına konmaz. Unix 0600/0700; Windows kullanıcı DACL koruması.
- Süreç keşfi doğrulanmış kurulum/kullanıcı kimliğine dayanır. Aynı Electron exe’sinin kesin Node-host kullanımı IDE’den ayrılır; yalnız penceresizlik veya `--import` işaretiyle koruma atlanmaz. Gerçek IDE/LS, belirsiz metadata ve PID yeniden kullanımı koruması korunur. [Süreç ayrımı](PROCESS-RECOVERY.md).
- Kota bilinmiyorsa null; ham model kimlikleri ve eşit yüzdeli bağımsız modeller korunur. Masaüstü sunum katmanı yalnız aynı modelin High/Medium/Low varyantlarını tek ortak kota satırında gösterir; cache ve JSON/CLI biçimi değişmez. Uygunluk kota/plan veya token biçiminden çıkarılmaz.
- Yerel Rune UI’de HTML yorumlanmadığından eski DOM enjeksiyonu sınıfı kaldırılır. Genel erişimli HTTP API eklenmez.

## Doğrulama

`cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`; sahte backend ile hesap/rollback/kilit/OAuth/parser/cache regresyonları. Rune headless demo sahneleri ve Runtime etkileşim testleri; gerçek hesaba, keyring’e veya Antigravity süreçlerine dokunmadan PNG ve ağaç çıktıları. Windows yerel derleme; Linux/macOS GitHub Actions matrisi. Gerçek Google OAuth ve diğer işletim sistemlerindeki canlı Antigravity uyumluluğu doğrulanmadığında açıkça belirtilir.
