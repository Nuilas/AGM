# Kurulumsuz Google girişi

0.5.1’de **Google ile hesap ekle** düğmesi ek dosya, istemci kimliği veya Google Cloud projesi istemeden çalışır. CLI’de aynı giriş `aio login` ile başlar. Giriş, sistemin varsayılan tarayıcısında kullanıcının hesap seçimi ve Google onayıyla tamamlanır; uygulama şifre veya tarayıcı çerezi istemez.

## İstemci kaydı

Varsayılan kayıt Antigravity’nin dağıtılan **kişisel masaüstü OAuth istemcisidir**. Client ID ve dağıtılan client secret, yerel Antigravity 2.29.0 `language_server.exe` içindeki sabitlerle birebir karşılaştırıldı. Karşılaştırmada kullanıcı hesabı, token kasası veya tarayıcı profili okunmadı. Aynı kayıt açık kaynak [Antigravity-Manager OAuth modülünde](https://github.com/lbjlaq/Antigravity-Manager/blob/9b82fb7ef51c42e9d1662a14bd5b718da0525cd8/src-tauri/src/modules/oauth.rs) de yayımlanmaktadır. Uygulama bu kaydı içerir; çalışma anında üçüncü taraf depodan kod/ayar indirmez ve kurulu Antigravity dosyalarını değiştirmez.

0.5.5 incelemesinde kurulu Antigravity 2.29.1 binary’sinin consumer seçim dalında da bu istemciyi kullandığı doğrulandı. Yeni profil kaydı, başka bir Antigravity sürecine aitmiş gibi rastgele `writer_id` üretmez. Kayıtlı hesaba doğrudan geçiş ve oturum kabul kontrolü [ACCOUNT-SWITCH.md](ACCOUNT-SWITCH.md) içinde açıklanır.

Bu değerler kullanıcı access/refresh token’ı veya özel sunucu anahtarı değildir. [RFC 8252 §8.5](https://www.rfc-editor.org/rfc/rfc8252.html#section-8.5), yerel uygulamayla birlikte dağıtılan ortak sırların uygulama kimliğini kanıtlayamayacağını belirtir. Akış bu nedenle **public native client + PKCE S256** olarak korunur; `client_secret` güvenlik sınırı sayılmaz. Google’ın istemci kaydını değiştirmesi veya iptal etmesi hâlinde uygulama güncellemesi gerekebilir.

## Akış ve güvenlik

- Tek, rastgele portlu `127.0.0.1` dinleyicisi ve kesin `/auth/callback` yolu kullanılır.
- Authorization isteği rastgele `state`, S256 challenge ve kullanıcı hesabı seçimini içerir. Callback’in Host/path/state değerleri doğrulanır; yanlış bir istek geçerli girişi iptal edemez.
- Google token ve userinfo istekleri sabit HTTPS uçlarına yapılır. TLS doğrulaması açıktır; proxy ve yönlendirme kapalıdır. Access token URL’ye veya loglara yazılmaz.
- E-posta yalnız Google userinfo yanıtındaki doğrulanmış kimlikten alınır. İmzası doğrulanmamış JWT kimlik kanıtı sayılmaz.
- Token yalnız hesap profilinin OS kasasına yazılır. Canlı Antigravity oturumu değiştirilmez; hesaba geçiş ayrı işlemdir.
- Giriş ekranında tarayıcıyı yeniden açma, görünür ilerleme ve iptal bulunur. İptal yalnız o denemeyi kapatır; uygulama veya sonraki giriş denemesi iptal edilmiş kalmaz.
- Kuyruktaki giriş daha başlamadan iptal edilirse tarayıcı açılmaz ve token kaydedilmez. Uygulamadan gerçek çıkış devam eden temizliği bekler. Sistem tepsisine gizlemek girişi veya arka plan işçisini iptal etmez.

## İsteğe bağlı özel istemci

Gelişmiş kullanım için veri kökündeki `oauth-client.local.json` desteği korunmuştur; **normal kullanımda bu dosya oluşturulmaz ve gerekmez**. Düz `client_id`/`client_secret` veya Google’ın `installed` nesneli biçimi kabul edilir. Açıkça tanımlanmış özel dosya geçersizse uygulama sessizce başka istemciye geçmez. Bu dosya Unix 0600 / Windows kullanıcıya özel izinlerle korunur ve Git’e eklenmez.

Doğrulama sonuçları [VALIDATION.md](VALIDATION.md) dosyasındadır. Gerçek bir Google hesabının seçilip onaylanması kullanıcı etkileşimidir; bu onay otomasyonla atlanmaz.
