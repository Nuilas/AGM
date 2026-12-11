# Kayıtlı hesaba doğrudan geçiş — 0.5.5

## Bildirilen davranış

“Bu hesaba geç” seçildikten sonra Antigravity’nin seçilen kayıtlı oturumu açması gerekir. Bu işlem yeni hesap ekleyen Google OAuth akışından ayrıdır. Kullanıcı, önceki sürümde Antigravity’nin yeniden giriş ekranına gittiğini bildirdi.

Python `Accounts.switch` ile Rust `Service::switch` karşılaştırıldı: iki sürüm de hedef credential’ı canlı kasaya aktarıp doğruluyor ve uygulamayı yeniden açıyordu. Arayüzdeki seçim de `Command::Switch` gönderiyordu; `Command::Login` çağrısı değildi. Buna rağmen eski Rust doğrulaması, Antigravity arayüzünün oturum kabul şartını tam ölçmüyordu.

**Gerçek kullanıcının canlı credential’ı incelenmediği için o oturumdaki tetikleyici kesinleştirilmedi.** Aşağıdaki uyumsuzluklar kaynak/statik tüketici sözleşmesi ve sahte regresyonlarla saptanıp düzeltildi; gerçek hesapla uçtan uca başarı iddiası değildir.

## Doğrulanan tüketici sözleşmesi

Kurulu Antigravity **2.29.1** uygulamasının statik dosyaları incelendi. `language_server.exe` SHA-256:

```text
dd122c1937d353f44920f306d36dee5542e036f8a9d4771373d6b2fc5d500dbb
```

Go kaynak dosyaları mevcutmuş gibi değerlendirilmedi; kaynak etiketleri binary’nin PCLN verisinden, çağrılar PE kodundan ve UI’nin derlenmiş JavaScript’inden okundu. İnceleme uygulama veya LS çalıştırmadı; Google’a bağlanmadı.

### Windows bayt biçimi

- Windows hedefi kesin olarak `gemini:antigravity`.
- Go okuyucusu `CredentialBlob` baytlarını doğrudan JSON olarak ayrıştırıyor; UTF-16 veya BOM dönüşümü yapmıyor.
- Önceki AIO yazıcısı mevcut kaydın tanınan UTF-16/BOM kodlamasını koruyordu. AIO bu kaydı kendi okuyucusuyla okuyabilirken Antigravity okuyamıyordu.
- **0.5.5 tüm yeni Windows credential yazımlarını BOM’suz UTF-8 yapar.** Eski UTF-16/BOM kayıtları AIO tarafından okunmaya devam eder; bilinmeyen kayıtların üzerine yazma veya silme koruması değişmez. 2560 bayt WinCred sınırı korunur.

### JSON biçimi

Antigravity’nin `StoredToken` biçimi OAuth alanlarını `token` nesnesinin içinde bekler:

```json
{
  "token": {
    "access_token": "örnek",
    "token_type": "Bearer",
    "refresh_token": "örnek",
    "expiry": "2099-01-01T00:00:00Z"
  },
  "auth_method": "consumer",
  "id_token_email": "hesap@example.test"
}
```

Go tüketicisinde düz OAuth için legacy fallback bulunur; ancak düz token’ın kökündeki `id_token_email`, `id_token`, `writer_id` veya tier metadatası bu fallback’i engelleyebilir. Sonuçta metadata dolu olsa bile iç `Token` boş kalabilir. Bu, AIO’nun kabul ettiği her eski düz kaydın Antigravity tarafından da kabul edildiği anlamına gelmez.

0.5.5 hedef aktarımında tanınan düz OAuth alanlarını `token` altına alır. E-posta, auth yöntemi ve diğer metadata korunur; milisaniye `expiry_date` varsa gerektiğinde RFC3339 `expiry` hazırlanır. Bilinmeyen biçim tahmin edilerek onarılmaz. **Zaten nested olan kaydın ham JSON metni yeniden serileştirilmez.**

AIO OAuth üreticisi zaten nested biçim kullanıyordu; düz kayıt sorunu bütün yeni OAuth profillerinin hatalı üretildiği şeklinde yorumlanmamalıdır. Yeni OAuth kayıtlarında Antigravity sürecine aitmiş gibi rastgele bir `writer_id` üretilmez. Yakalanmış kayıtların mevcut `writer_id` alanı topluca silinmez; bu alan hesap kimliği veya giriş için zorunlu bir alan değildir.

### Oturum kabulü ve kota farklıdır

Antigravity UI önce saklı token varlığını, sonra `GetAuthStatus().authResult.hasValidAuth` sonucunu kontrol eder. `GetUserStatus` üzerinden bir e-posta/kota alınması bu koşulun yerine geçmez.

Consumer doğrulaması `LoadCodeAssist`, gerektiğinde `OnboardUser` ve kullanıcı durumu kontrolünü içerir. Dolayısıyla **GetAuthStatus salt okunur bir hesap gözlemi değildir**; sağlayıcının normal hesap hazırlama adımını çalıştırabilir. Uygunluk veya ek doğrulama gereksinimi AIO tarafından atlanmaz.

Yeni `account_id`, cookie, hesap-listesi veritabanı yaması veya token alanı kabul etmeyen `Login` RPC’siyle sözde handoff eklenmedi. Kayıtlı token’ın restore yolu zaten Antigravity’de bulunur. Yerleşik OAuth istemcisinin consumer dalında kullanıldığı da statik olarak doğrulandı.

## Yeni geçiş sırası

- Kayıtlı profil ve credential kimliği kontrol edilir; açık IDE yalnız kullanıcının istediği kontrollü kapatma yoluyla kapatılır.
- Önceki canlı kayıt, hedef kasa ve önbellek geri alma için korunur.
- Hedef aktarım biçimi hazırlanır ve canlı credential yazılır.
- İzole LS’de **GetAuthStatus**, ardından **GetUserStatus** çağrılır. `hasValidAuth=true`, `ineligible=false` ve hedef e-posta eşleşmesi birlikte gerekir.
- Başlangıçta henüz hazır olmayan oturum sınırlı süreyle tekrar kontrol edilir; `Login`/tarayıcı girişi çağrılmaz.
- Yenilenen hedef token profil kasasına senkronize edilir; durum kalıcılaştırıldıktan sonra Antigravity açılır.
- Başarısızlıkta eski canlı JSON, uygulama metadatası, hedef kasa ve kota önbelleği geri alınır. Geri alma hatası gizlenmez. Windows’ta JSON içeriği korunurken yazım kodlaması Antigravity’nin beklediği UTF-8 olur.

CLI’de açıkça verilen `--no-validate`, oturum kabul kontrolünü de atlar; arayüz bu seçeneği kullanmaz. Normal kota yenilemesi auth uygunluğunun yerine geçmez ve yeni geçiş kontrolü kota sorgularının politikasını değiştirmez.

## Süre uyarısı — 0.5.6

Kasadaki access token’ın `expiry` tarihi geçmiş olabilir; geçerli refresh anahtarı varken Antigravity token’ı kendisi yeniler. Önceki arayüz yalnız tarihe bakarak “Access token süresi dolmuş; yenileme gerekiyor.” gösterdiği için başarıyla doğrulanmış oturumda da yanıltıcı olabiliyordu.

0.5.6’da canlı oturum şeridi bu bilgiyi refresh anahtarına göre verir:

- Refresh anahtarı varsa süre uyarısı gösterilmez; yenileme otomatiktir.
- Refresh anahtarı yoksa “Access token süresi dolmuş ve yenileme anahtarı yok; Antigravity’de yeniden giriş yapın.” gösterilir.

Uyarının gizlenmesi oturum doğrulaması değildir; geçiş hazırlığı hâlâ `GetAuthStatus.hasValidAuth && !ineligible` ve hedef e-posta eşleşmesini ister. Değişiklik yalnız sunum katmanındadır; canlı credential, token biçimi veya geçiş politikası değişmez.

## Alternatif dosya deposu

Antigravity bazı SSH/WSL/container veya özel çalışma kiplerinde keyring yerine dosya deposunu seçebilir. Bu, normal native Windows’ta yalnız D-Bus bulunmamasından kaynaklanmaz. Ayrıca uygulamada koşullu timeout-marker desteği vardır.

Bu makinede yalnız metadata düzeyinde varsayılan `~/.gemini/jetski-standalone-oauth-token` yoluna bakıldı; bulunmadı. `~/.gemini/cache` dizini de yoktu. Dosya veya marker içeriği okunmadı. **Dosya fallback’i bu şikâyetin kanıtlanmış nedeni değildir.** Marker silinmedi, gerçek token dosyası oluşturulmadı ve kullanıcıya veritabanı/ayar temizleme işlemi yüklenmedi.

## Regresyon ve güvenlik sınırları

- Gerçek pointer olaylarıyla 1240 ve 640 genişlikte seçilen profilin `Switch` kuyruğuna gittiği, Google ekleme akışının başlamadığı denetlenir.
- Yerel sahte HTTP sunucusu auth → kullanıcı durumu sırasını, hazır olmayan oturumu yeniden denemeyi, eksik/uygunsuz auth sonucunun reddini ve hata metni maskelemesini sınar. Gerçek Antigravity/Google sunucusu değildir.
- Servis testleri yazım → oturum hazırlama → kimlik/kota → yeniden açma sırasını ve auth reddinde tam geri almayı sınar. Düz profil aktarımı normalize olur; başarısızlıkta orijinal kayıt korunur.
- İki ayrıca çalıştırılan Windows testi rastgele `aio-antigravity-selftest:_aio-selftest-…` sentinel kayıtları kullanır. UTF-8, UTF-8 BOM, UTF-16LE ve UTF-16LE BOM eski kayıtları yeni UTF-8 yazımına döner; bilinmeyen ve fazla büyük yazım önceki sahte kaydı değiştirmez. Testler kendi kayıtlarını siler. Gerçek `gemini:antigravity` kaydı kullanılmaz.
- Native Rune smoke yalnız kendi `--demo` PID/HWND’sini kullanır; seçilen profili, geçiş onayını ve demo komutunu doğrular. Gerçek hesaba geçmez.

Gerçek Google hesabına izin verilmedi; gerçek kullanıcı token’ı okunmadı/değiştirilmedi ve kullanıcının Antigravity süreçleri açılmadı/kapatılmadı. Tam sonuçlar ve platform sınırları [VALIDATION.md](VALIDATION.md) içindedir.

**Eski Python referansına ilişkin güvenlik notu:** `aio/keyring.py` içindeki tokeninfo sorgusu access token’ı URL parametresinde taşıyor; bu, hassas verinin URL/loglara sızma riskidir. Rust yolu bu davranışı kullanmaz; sağlayıcı istekleri TLS ve başlık/form kullanır, token ve sağlayıcı hata içerikleri çıktılara dökülmez.
