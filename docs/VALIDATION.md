# 0.5.10 doğrulama raporu

Tarih: **2026-11-10**. Yerel hedef: **Windows 11 Pro 10.0.26100, x86_64-pc-windows-msvc**. Araç zinciri Rust **1.99.1**, Rune/rune-kit commit’i `3ff3cc6152b9034a1d996e3a5575c51fab3b56b8`.

## Yerleşim düzeltmesi — 2026-11-10

Hesap adı/e-posta ile geçiş/yenile düğmeleri ayrı satırlara alındı. Başlıkta anlık yerleşim kullanılarak hızlı hesap seçiminde öğelerin birbirinin üzerinden kayması önlendi. Yarım kalan `SetWindowThemeNonClientAttributes` / `WTNCA_VALIDBITS` kullanımı, kilitli `windows-sys` sürümündeki `SetWindowThemeAttribute(WTA_NONCLIENT, WTA_OPTIONS)` API’siyle değiştirildi.

Bu düzeltme için yeniden yürütülen kontroller:

- `cargo test --locked --workspace`: **203 geçti, 0 başarısız**, beş özel fixture atlandı; desktop 82 test. İki yeni regresyon uzun hesap adı/e-posta ile kimlik/eylem ayrımını ve kota satırları/seçenekler/sabit alt çubuğun çakışmamasını denetler.
- `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo fmt --all --check` ve `git diff --check`: başarılı.
- `cargo build --locked -p aio-desktop`: başarılı; güncel ikili `target/debug/aio-desktop.exe`.
- Native `tests/layout-smoke.ps1`: kendi `--demo` sürecinde görünür 400×520 istemci alanı, sistem menüsü/küçültme/büyütme stil bitlerinin kaldırılması, UI Automation ile Stüdyo seçimi, kimlik ve eylemlerin ayrık sınırları ve doğru profil geçiş onayı doğrulandı. Pencere keşfi aynı PID’deki sıfır boyutlu tepsi penceresini dışlar. Test yalnız oluşturduğu demo sürecini kapatır.
- Rune offscreen koyu/açık hesap ayrıntısı, 400×520 ayarlar ve genel hesap listesi görüntüleri üretildi ve görsel olarak incelendi. Bunlar native Acrylic ekran yakalaması değildir.
- İlk release denemesi açık ikilinin dosya kilidi nedeniyle başarısızdı. Kullanıcının “Güncelle ve aç” onayından sonra çalışan eski süreç kalmadığı doğrulandı; `cargo build --locked --release -p aio-desktop` başarılı oldu. Yeni release üzerinde native `layout-smoke.ps1` yeniden geçti. Ardından `target/release/aio-desktop.exe` normal modda açıldı; görünür ana panel, UI Automation’daki Ayarlar düğmesi ve kaldırılmış native başlık stilleri doğrulandı.

Demo testlerinde gerçek hesap, keyring, OAuth ağı ve Antigravity süreçleri kullanılmadı. Kullanıcının onayıyla normal uygulama başlatıldı; ayrıca hesap geçişi, OAuth girişi veya Antigravity açma/kapatma komutu tetiklenmedi. Commit/push veya paketleme yapılmadı. Aşağıdaki tablolar önceki 0.5.10 çalışmasının tarihsel doğrulama kaydıdır.

## Sonuç özeti

| Kontrol | Sonuç |
|---|---|
| `cargo fmt --all --check` | Başarılı. |
| `cargo clippy --locked --workspace --all-targets -- -D warnings` | Başarılı; uyarı yok. |
| `cargo test --locked --workspace` | **201 geçti, 0 başarısız.** Beş native Windows fixture ayrıca çalıştırılmak üzere atlanır. |
| `cargo test --locked -p aio-core --lib admin_owned_ -- --ignored` | İki Administrators fixture: **2 geçti, 0 başarısız.** |
| `cargo test --locked -p aio-core --lib platform::credentials::imp::tests:: -- --ignored` | Rastgele sentinel kayıtlarıyla iki WinCred fixture: **2 geçti, 0 başarısız.** |
| Toplam yürütülen farklı Rust testi | **206 başarılı.** |
| `cargo build --locked --release --workspace` | Başarılı; Windows `aio.exe` ve `aio-desktop.exe`, sürüm 0.5.10. |
| CLI ve headless çalıştırması | Release `aio --version`: `aio 0.5.10`; `--scene dashboard --tree <dosya>` çıktı üretti. |
| Native cam arayüzü (`material-smoke.ps1`) | `--demo` ile DWM `DWMSBT_TRANSIENTWINDOW` değeri **3**, `AIO_MATERIAL=off` ile **1** doğrulandı; `DwmExtendFrameIntoClientArea` (`-1`) ve GDI yönlendirme yüzeyi sıfırlama (`PatBlt(..., BLACKNESS)`) ile gerçek cam geçirgenliği ve bulanıklık etkinleştirildi. |
| Geçmiş native sistem tepsisi (0.5.7) | Çarpıyla gizleme, durum korunarak geri açma, küçültülmüş pencereyi geri yükleme, yerel Göster/Çıkış menüsü ve kod 0 ile çıkış geçti. |
| Süresi dolmuş token uyarısı | Refresh anahtarı varken gizlenir; yalnız anahtarsız kayıtta yeniden giriş istenir. İki Rune Runtime testi geçti. |
| Geçmiş native hesap geçişi arayüzü (0.5.8) | Stüdyo seçimi, hedef profil onayı ve demo komutu geçti; Google hesap ekleme ekranına geçilmedi. |
| Geçmiş native ortak kota görünümü (0.5.8) | Gemini Pro özeti ve tek ayrıntı satırı, 3/4 bilinen model, ayrı Flash/Claude/GPT geçti. |
| Geçmiş native ayarlar ve hesap ekleme (0.5.8) | Ayarlar/Kaydet, Hesap ekle, Google önizlemesi ve kapatma geçti. |
| Gerçek süreç keşfi (0.5.4) | Pencere kapalıyken iki Node yardımcısı varken `running: false`; süreçler değiştirilmedi. Sonraki sürümlerde gerçek süreç kontrolü tekrarlanmadı. |
| Gerçek veri kökü başlangıcı ve sahiplik (0.5.2) | Storage + native Service başlangıcı başarılı; kullanıcı sahipliği, korumalı DACL ve tek kullanıcı ACE doğrulandı. |
| Gerçek Google yetkilendirme başlangıcı (0.5.2) | HTTPS HTTP 302 ile `/v3/signin/identifier`; OAuth hata yönlendirmesi yok. Sonraki sürümlerde harici istek tekrarlanmadı. |

Standart test dağılımı: CLI **4**, core/HTTP OAuth/auth/izin/süreç/token biçimi **50**, veri/ayrıştırma **20**, süreçler arası kilit **2**, sahte backend servis işlemleri **45**, desktop gruplama/süreç mesajı/Rune UI/geçiş/başlangıç/kapanış/tepsi/cam arayüzü **80**.

## Minimal cam arayüzü ve gerçek DWM cam/blur — 0.5.10

Arayüz daha da minimalleştirildi ve sabit boyutlu sistem tepsisi açılır paneline (flyout) dönüştürüldü:
- Pencere **400×520** sabit boyutta (`resizable: false`, `min_size = max_size = (400.0, 520.0)`), üst başlık çubuksuz (`borderless: true`, Windows 11 yuvarlatılmış köşeli `DWMWCP_ROUND`) olarak sağ alt görev çubuğu/sistem tepsisi köşesinde (`rcWork` içine 12 pt kenar boşluğuyla, `WS_EX_TOOLWINDOW` ile) konumlandırılır.
- Sistem tepsisi simgesine tıklanınca pencere açılır/kapanır (`AllowSetForegroundWindow` + `place_and_activate`); pencere dışına tıklanınca (`on_focus(false)`) veya `Esc` tuşuna basılınca sistem tepsisine gizlenir (`note_focus_lost` ile tepsi tıklama yarış durumu engellenir).
- Halka özetleri (`model-summary`), model ailesi katlama başlıkları (`family-*`) ve gereksiz durum/uyarı metinleri (`Canlı oturum Kimlik okunamadı`, `Uygunluk bilinmiyor`, `Önbellekteki son değerler gösteriliyor.`, `Kalan kota`, `5 / 5 modelin kotası biliniyor`, `Son veri …`, `Hesaplar güncel.`) kaldırılarak tüm modeller tek düz kota listesinde toplandı.
- İlerleme çubukları 4 pt inceliğe indirildi; ikincil profil eylemleri (`Ana hesap yap`, `Yeniden adlandır`, `Profili sil`) daraltılabilir `› Hesap seçenekleri` (`account-options`) başlığı altına alındı; alt çubukta yalnız canlı durum göstergesi (`Antigravity açık` / `Antigravity kapalı`), güç düğmesi (`toggle-app`) ve tümünü yenile düğmesi (`refresh-all`) yer alır.
- Serin/nötr cam paletine (`#191c24` koyu sayfa, `#12151c` koyu ray, `#f6f8fc` açık sayfa) geçildi; kabuk dolgusu koyu temada `0.10`, açık temada `0.16`, ray ise `0.28` opaklık kullanır (`AIO_MATERIAL=off` durumunda `1.0` opak fallback). [UI-DESIGN.md](UI-DESIGN.md).

Windows 11 DWM cam ve bulanıklık hattı tamamlandı:
- `DWMWA_SYSTEMBACKDROP_TYPE = DWMSBT_TRANSIENTWINDOW` (`3`) ve `DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND` (`2`) ile birlikte `DwmExtendFrameIntoClientArea` (`MARGINS { -1, -1, -1, -1 }`) uygulanarak sistem arka plan malzemesinin istemci alanına uzanması sağlandı (`AIO_MATERIAL=off` durumunda `DWMSBT_NONE` ve `0` kenar boşluğu).
- `winit` penceresinin başlangıçta oluşturduğu GDI yönlendirme bitmap’inin (`SFMLOGICALSURFACE`) opak beyaz (`0xFFFFFFFF`) dolgusu, pencere görünür olduğunda ve istemci boyutu değiştiğinde `PatBlt(..., BLACKNESS)` (`0x00000000` premultiplied saydam) ile sıfırlanarak DX12/DirectComposition katmanı altındaki DWM bulanıklığının örtülmesi giderildi.
- `crates/aio-desktop/tests/material-probe.rs` ve `material-smoke.ps1` yalnız kendi başlattığı `--demo` süreçlerini ve sahipli arka plan desen penceresini (`CreateForWindow`) kullanır; masaüstü/monitör yakalama (`CreateForMonitor`) yapılmaz.

Altı yerleşim/erişilebilirlik regresyonu (400×520, 640×820 ve 1240×820 pencerelerde başlık/eylem görünürlüğü, çakışmasız hızlı hesap seçimi, klavye gezinmesi, geçiş yer tutucusu, kesin kota değerinin erişilebilirliği ve durum duyuruları) yeni tek-liste minimal düzen ve `account-options` ile doğrulandı. Desktop **80** standart test; toplam **201 standart + 4 core fixture + 1 native material probe**.

## Antigravity cam arayüzü — 0.5.8 (geçmiş)

Arayüz yalnız Antigravity hesaplarına odaklanır: 60 pt sol ray hesap avatarları, Tüm hesaplar özeti, tek hesap odağı ve hizalı kota meter’ları. Sağlayıcı listesi yoktur; Antigravity kota yanıtındaki Claude/GPT adları yalnız model satırıdır. [UI-DESIGN.md](UI-DESIGN.md).

Tasarım tokenları dataviz palette validator ile doğrulandı: koyu `#548fee` / yüzey `#242128`, açık `#3269c2` / `#f7f5f8`; lightness, chroma, CVD, normal-vision ve kontrast denetimleri PASS. Metin kontrastı koyuda 13.93/7.62, açıkta 14.57/5.64. Bilinmeyen kota sıfır gösterilmez; `<1%` / `>99%` yalnız halka kısaltmasıdır, kesin değer satır ve yardım metninde kalır.

Windows 11 DWM `DWMSBT_TRANSIENTWINDOW` Acrylic istendi ve kabul edildi (okunan değer 3). Yüzey DX12 + DirectComposition ile saydam çizildi; Rune “transparency unavailable” uyarısı vermedi. Windows bu malzemede masaüstü duvar kağıdı katmanını bulanıklaştırır; kontrollü arka plan penceresinin renk değişimi cam pikselini değiştirmedi (0,000 RGB), bu yüzden doğrulama arka plan penceresine değil cam/opak A/B ölçümüne dayanır. Kabuk tinti 0,80 alpha ile cam modunda `(44,48,66)`, `AIO_MATERIAL=off` opak yolda tam sayfa rengi `(36,33,40)` ölçüldü; ortalama fark 16,33. Native `tests/material-smoke.ps1` iki modu, UIA hesap özetini, aramayı ve yalnız görünüm seçimini denetledi; süreçler kapandı. 0.5.9 bu tinti koyuda 0,45’e, açıkta 0,55’e indirerek aynı malzemenin daha büyük payını görünür kılar; yeni ekran ölçümü bu oturumda yinelenmedi.

Yeni 14 test: 6 Rune Runtime ray/özet/arama/boş kota testi, 1 en küçük pencere modal testi, 3 kota metin biçim testi, 1 avatar baş harf testi ve 3 malzeme/politika testi. Desktop 55 → 69. Dört native pencere görüntüsü cam arayüzle yeniden alındı; ayrıca `acrylic-native-window.png` ve `acrylic-native-overview.png` eklendi. İki Administrators ve iki WinCred testi toplam sayıya ayrı eklenmiştir. Doc-test örneği yoktur.

## Sistem tepsisi ve güvenli çıkış — 0.5.7

[Tepsi sözleşmesi ve test sürücüsü](SYSTEM-TRAY.md) ayrıntılıdır. Windows’ta yalnız tepsi başarıyla kurulduğunda `App::keep_running` etkinleşir. Çarpı pencereyi gizler, state ve arka plan işçisi kalır; Göster/birincil aktivasyon geri açar. Çıkış, `on_quit → Model::shutdown` üzerinden iptal, olay alıcısını bırakma ve işçi join sırasını tamamlar. `Drop` aynı idempotent kapanışı kullanır. Tepsi kurulamazsa normal kapatma korunur; Linux/macOS ve headless kipte erişilemez arka plan süreci oluşturulmaz.

Dört yeni saf tepsi testi ve bir açık kapanış/dolu kuyruk/idempotence testi geçti. Native `tests/tray-smoke.ps1`, yalnız kendi `--demo` PID/HWND’sinde Windows Shell simge kaydını, `WM_CLOSE` ile gizlemeyi, tepsi callback aktivasyonuyla aynı profil/onay durumuna dönüşü ve küçültülmüş pencerenin geri yüklenmesini denetledi. Sağ tık callback’iyle açılan gerçek Windows popup menüsündeki Göster ve Çıkış öğelerine pointer girdisi gönderildi. Süreç kod 0 ile çıktı, tepsi penceresi kaldırıldı. Menü görüntüsü yalnız test popup’ından alındı. Headless ağaç çalıştırması tepsi oluşturmadan tamamlandı. Gerçek Windows oturum kapatma/Explorer yeniden başlatma testi yapılmadı.

## Kayıtlı hesaba geçiş — 0.5.5/0.5.6

[Hesap geçişi sözleşmesi ve inceleme sınırları](ACCOUNT-SWITCH.md) ayrıntılıdır. Python `Accounts.switch`, Rust `Service::switch`, UI komutu ve kurulu Antigravity 2.29.1’in statik tüketici yolu karşılaştırıldı. İnceleme gerçek credential/state/settings/DB içeriği, IDE/LS çalıştırması veya Google isteği kullanmadı. Kullanıcının gerçek oturumundaki tetikleyici bu sınırlar içinde kesinleştirilemedi.

Düzeltilen uyumluluk boşlukları:

- **Bayt biçimi:** eski Windows UTF-16/BOM kaydı AIO tarafından okunabilse de Go tüketicisi ham UTF-8 JSON bekler. Yeni yazımlar BOM’suz UTF-8; bilinmeyen kaydın üzerine yazma/silme ve 2560 bayt sınırı korunur.
- **JSON biçimi:** tanınan düz OAuth kaydı hedef aktarımında `StoredToken.token` altında hazırlanır. Metadata ve JWT’den gelen görüntüleme e-postası korunur; bu metadata kimlik/uygunluk kanıtı sayılmaz. Nested kaydın ham JSON’u değişmez. Başarısız aktarımda orijinal kayıt geri alınır.
- **Oturum kabulü:** yeni native `prepare_switch`, izole LS’de önce `GetAuthStatus.hasValidAuth && !ineligible`, sonra `GetUserStatus.email` hedef eşleşmesini denetler. Kota yanıtı oturum kabulü yerine geçmez. Hazırlık başarısızsa yeni Google Login çağrılmaz ve uygulama açılmaz.
- **Yeni OAuth kayıtları:** süreç sahibi olmayan rastgele `writer_id` eklenmez. Mevcut yakalanmış payload’ların bu alanı topluca temizlenmez.

Yeni kapsam: dört taşınabilir token-biçimi testi, beş gerçek loopback/sahte LS HTTP testi, üç servis işlem testi ve bir Rune pointer/kuyruk testi. HTTP testleri auth → kimlik sırası, hazır olmayan oturumu yeniden deneme, eksik/false/uygunsuz auth reddi, normal kota yolunun korunması ve hata maskelemesini denetler. Servis testleri yazım → hazırlık → kota/kimlik → start sırasını, yeni OAuth çağrılmamasını, auth reddinde tam geri almayı ve düz profil aktarımını sınar. UI testi 1240/640 genişlik ile açık/kapalı IDE durumunda seçilen profilin doğru kuyruğa gönderildiğini doğrular.

0.5.6’da canlı oturum şeridindeki süre uyarısı gerçek oturum durumundan ayrıldı. Kasadaki access token’ın tarihi geçmiş olsa bile refresh anahtarı varsa Antigravity token’ı kendisi yeniler; bu durumda uyarı gösterilmez ve doğrulanmış oturumla çelişen “yenileme gerekiyor” metni kaldırıldı. Yalnız refresh anahtarı olmayan kayıtta “Antigravity’de yeniden giriş yapın” bilgisi gösterilir. İki yeni Rune Runtime testi bu iki durumu 1240 genişlikte denetler. Uyarının gizlenmesi oturum doğrulamasının yerine geçmez; `GetAuthStatus` sonucu ve uygunluk rozeti değişmeden korunur.

İki native WinCred testi yalnız rastgele `aio-antigravity-selftest:_aio-selftest-…` kayıtlarını oluşturdu. Eski dört kodlama biçimiyle seed edilen sahte kayıt, üretim yazıcısıyla BOM’suz UTF-8’e döndü; baytlar doğrudan JSON olarak çözüldü ve Unicode/ek alanlar korundu. Bilinmeyen blob, silme isteği ve fazla büyük yazım önceki sahte kaydı değiştirmedi. Fixture kayıtları silindi. **Gerçek `gemini:antigravity` kaydı okunmadı/değiştirilmedi; Go uygulaması çalıştırılmadı.**

Antigravity’nin `GetAuthStatus` yolu gerektiğinde sağlayıcıda `OnboardUser` çalıştırabilir; salt okunur bir gerçek-hesap testi sayılmaz. Bu teslimde yalnız sahte HTTP karşılığı çağrıldı. Uygunluk veya sağlayıcının ek doğrulama gereksinimi atlanmaz.

Alternatif credential-file/timeout-marker yolları yalnız kurulu koddan incelendi. Varsayılan token dosyası metadata aramasında bulunmadı, `~/.gemini/cache` dizini yoktu. Hiçbir token/marker içeriği okunmadı, marker silinmedi; dosya fallback’i gerçek şikâyetin nedeni olarak sunulmadı.

## Korunan süreç ayrımı — 0.5.4

Pencere kapalıyken “Antigravity tamamen kapanmadı; kota okunmadı.” hatasının önceki düzeltmesi korunur. Aynı exe’nin doğrulanmış Node kullanımı IDE’den ayrılır; yalnız `--import` veya pencere bulunmaması muafiyet değildir. Kullanıcı/yol/PID/başlangıç zamanı/argv kimliği environment okumasından önce ve sonra bağlanır. Renderer/GPU/utility ve gerçek LS korunur; yalnız aday PID’lerin environment’ından sır içermeyen runtime ipucu alınır.

**19 süreç modülü testi** ve üç desktop süreç mesajı testi 0.5.5 ve 0.5.6’da yeniden geçti. Kapanış tamamlanmazsa son denemede kalan PID’ler gösterilir; kasa/probe çağrılmaz. UI otomatik zorla sonlandırma istemez. [Süreç ayrımı](PROCESS-RECOVERY.md).

Gerçek makine kontrolü 0.5.4’te yapıldı: PID 2548/30484 Node yardımcıları önce/sonra aynı kaldı, keşif `running: false, pids: []` döndü. Storage/bootstrap, keyring, hesap, IDE/LS başlatma veya kapatma yapılmadı. 0.5.5 testi bunu tekrar gerçek süreçlerle çalıştırdığı şeklinde sunulmaz.

## Korunan ortak model kotası — 0.5.3

High/Medium/Low sunum katmanında tek model ve ortak kota satırıdır. Varyantlar farklı değer bildirirse bilinen en düşük geçerli oran ve ona ait reset seçilir; bilinmeyen sıfır değildir. Core parser, ham ID’ler, cache ve CLI/JSON değişmez; aile/nesil/bağımsız modeller birleştirilmez.

**11 saf gruplama testi ve iki Rune Runtime testi** 0.5.5 ve 0.5.6’da yeniden geçti. 1240/640 genişlik, sayaçlar, aile aç/kapat, %20 minimum örnek ve doğru reset kapsamı korunur. Native 0.5.5 demo penceresinde tek Pro/ayrı Flash-Claude-GPT ve 3/4 bilinen model ayrıca doğrulandı.

## Korunan Windows başlangıcı ve işçi yaşam döngüsü

0.5.2’de bireysel kullanıcıya zaten FullControl verilmiş `Administrators` sahipli `.all-in-one` metadatası dar kapsamda onarıldı. Başka kullanıcı sahipliği, grup-only erişim, sınırlı ACL ve reparse korumaları korunur; ayrıcalık açılmaz. Gerçek Storage + native Service kurulumu o sürümde başarılıydı; bootstrap/giriş veya gerçek token testi yapılmadı.

0.5.5 ve 0.5.6’da iki geçici Administrators fixture ayrıca yeniden geçti: içerik korunarak kullanıcı sahipliği + özel DACL, mevcut kilit/dizinlerle güvenli Storage başlangıcı. [Başlangıç düzeltmesi](STARTUP-RECOVERY.md).

Başlangıç nedeni/retry, Ready öncesi kilit, dolu/kopuk kanal ayrımı, tek işçi, snapshot sıralaması, girişe özel cancellation ve receiver-kapat → worker-join testleri yeniden geçti. Pointer ile retry sonrası Ready ve hesap ekleme eylemi test edilir. Gerçek kullanıcı veri köküne bu sürümde yeniden müdahale edilmedi.

## OAuth ve güvenlik

Kurulumsuz giriş, PKCE S256, kesin callback Host/path/state, zaman aşımı ve girişe özel iptal korunur. Fresh-install ve tam sahte HTTP callback testleri özel istemci dosyası olmadan geçti. Token formu, doğrulanmış userinfo, profil kaydı ve mevcut canlı oturumun değişmemesi birlikte denetlendi. Kullanıcı reddi/iptal sonrası yeniden deneme çalışır. [OAUTH.md](OAUTH.md).

Gerçek Google preflight yalnız 0.5.2’de, çerez/hesap olmadan yapıldı; kullanıcı adına izin verilmedi. 0.5.5 ve 0.5.6’da gerçek ağ/OAuth hesabı kullanılmadı. Eski Python referansındaki tokeninfo-URL riski yeni Rust yoluna taşınmadı.

## Arayüz çalıştırması

0.5.9 release ikilisiyle altı offscreen sahne PNG’si (koyu/açık dashboard, overview, empty, settings 420×560, error) ve bir dashboard ağacı üretildi. `material-smoke.ps1` ekran yakalamadan native `--demo` pencerelerini çalıştırdı: DX12 saydam yüzey, DWM=3/1, özet, UIA araması ve Stüdyo ayrıntısına geçiş doğrulandı. İki demo süreci test sonunda kapandı. Native piksel A/B ölçümü ile diğer beş native GUI senaryosu bu sürümün başarı kaydına dahil değildir.

0.5.8 release ikilisi **kendi `--demo` PID/HWND’leriyle** çalıştırılmıştı (geçmiş kayıt):

- Stüdyo seçimi → Bu hesaba geç → doğru profil onayı → demo Kapat ve geç; Google ekleme ekranı açılmadı.
- Ortak model kotası ve aile aç/kapat.
- Ayarlar → Kaydet düğmesi.
- Hesap ekle → Google ile hesap ekle → native önizleme → Kapat.
- Sistem tepsisi: çarpıyla gizleme, aktivasyon/Göster ile geri açma, korunmuş profil/onay durumu, küçültülmüş pencere ve Çıkış.
- Cam arayüz: Tüm hesaplar özeti → “studio” araması → Stüdyo ayrıntısı; canlı kimlik değişmedi. DWM Acrylic ve `AIO_MATERIAL=off` opak yol A/B ölçüldü.

0.5.8 UI Automation kökü test HWND’sinden PID doğrulamasıyla alındı; pencere/tepsi görüntüleri yalnız test senaryolarına aitti. Bu eski görüntüler 0.5.9 paketine alınmaz. Yeni paketteki altı offscreen görüntü gerçek masaüstü veya hesap verisi içermez.

## Doğrulama sınırları

- Gerçek Google hesabı seçilip izin verilmedi. Gerçek refresh token ile uçtan uca Antigravity hesap geçişi, gerçek kota RPC’si ve OS bildirim teslimi denenmedi.
- Kullanıcının Antigravity süreçleri açılmadı/kapatılmadı; mevcut canlı oturum veya gerçek token değiştirilmedi. Mock/WinCred sentinel/yerel HTTP/demodaki başarı gerçek hesap kabulü kanıtı değildir.
- Linux/macOS native derleme, Keychain/Secret Service ve gerçek pencere çalıştırmaları bu Windows makinede yapılmadı. CI matrisi hazır; commit/push/PR yapılmadığından GitHub’da çalıştırılmadı.
- Windows’ta çarpı yalnız sistem tepsisine gizler; gerçek Çıkış cooperative cancellation kullanır. SIGKILL, sistem çökmesi, elektrik kesintisi ve zorla öldürme için tam crash-recovery journal yoktur.
- Tüm AIO süreçleri aynı `AIO_HOME` kullanmalıdır. Google istemcisi, Antigravity özel RPC’si ve etkin credential-store seçimi sürümler arasında değişebilir.
- Paket imzasız geliştirme sürümüdür; installer/otomatik güncelleme içermez.
- 0.5.9’da native DWM isteği ve UIA gezinmesi ekran yakalamadan doğrulandı; piksel A/B ölçümü, native blur’un yeni tint ile görsel karşılaştırması ve diğer beş native GUI senaryosu doğrulanmış sayılmaz. Eski 0.5.8 piksel ölçümü yeni tintin ölçümü değildir.

## Paket bütünlüğü

Paket Windows ikililerini, Rust kaynaklarını, belgeleri, altı güncel offscreen sahne görüntüsünü ve Cargo.lock ile çözümlenen paketlerin lisans envanterini içerir. `BUILD-MANIFEST.json` ikili/kaynak hash’lerini, `.sha256` tüm ZIP’in hash’ini taşır. Paketleme CRC ve manifest denetimi yapar; ayrıca arşiv güncel kaynak/ikiliyle tekrar karşılaştırılır ve iki exe yeni boş smoke dizinine çıkarılır. Hash yayıncı imzası değildir.

Paket **936 lisans dosyası** ve altı güncel offscreen görüntü taşır; eksik lisans metni yoktur. Kesin kaynak sayısı doğrulayıcı çıktısında, ZIP SHA-256 değeri `.sha256` dosyasında raporlanır. Smoke dizini `.research/downloads/release-smoke/0.5.9-…` altında üretilir; çıkarılan `aio.exe --version` ve `--help` sınanır.

Eksik upstream lisanslar önceki sabit commit envanterinden tamamlanır; köken URL/hash kayıtları `LICENSE-SOURCES.json` içindedir. Yerel istemci dosyası veya gerçek hesap verisi pakete alınmaz.
